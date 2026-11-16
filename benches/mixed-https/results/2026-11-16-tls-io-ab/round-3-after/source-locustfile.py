"""Two page transactions with ten concurrent static assets each."""
import base64, datetime, json, os, random, re, time
from contextlib import contextmanager
import gevent
from gevent.pool import Pool
import gevent.ssl
# Reuse TLS configuration, not connections. Accept cafile so geventhttpclient does not
# reload a CA bundle per user even though this local fixture uses unverified TLS.
SSL_CONTEXT = gevent.ssl._create_unverified_context()
from locust import FastHttpUser, constant_pacing, task, events
from locust.dispatch import UsersDispatcher

class SmoothDispatcher(UsersDispatcher):
    """Locust 2.32.6 ramp adapter: one user per dispatch instead of one-second batches."""
    def new_dispatch(self, target_user_count, spawn_rate, user_classes=None):
        super().new_dispatch(target_user_count, spawn_rate, user_classes)
        self._user_count_per_dispatch_iteration = 1
        self._wait_between_dispatch = 1 / spawn_rate
        self._dispatch_epoch = time.perf_counter()
        self._dispatch_number = 0

    @contextmanager
    def _wait_between_dispatch_iteration_context(self):
        began = time.perf_counter()
        yield
        self._dispatch_iteration_durations.append(time.perf_counter() - began)
        self._dispatch_number += 1
        if self._current_user_count != self._target_user_count:
            gevent.sleep(max(0, self._dispatch_epoch + self._dispatch_number / self._spawn_rate - time.perf_counter()))

@events.init.add_listener
def configure_dispatch(environment, **kwargs):
    environment.dispatcher_class = SmoothDispatcher

TOKEN = 'benchmark-token-0123456789'
PATTERN = re.compile(r'token=(benchmark-token-[0-9]+)')
END = 0
MAX_USERS = 0
@events.test_start.add_listener
def start(environment, **kwargs):
    global END
    END = time.monotonic() + float(os.environ['SECONDS'])
@events.spawning_complete.add_listener
def spawned(user_count, **kwargs):
    global MAX_USERS
    MAX_USERS=max(MAX_USERS,user_count)
@events.quitting.add_listener
def finish(environment, **kwargs):
    total = environment.stats.total
    data = {'requests':total.num_requests, 'errors':total.num_failures, 'maxUsers':MAX_USERS}
    with open(os.environ['SUMMARY_FILE'], 'w') as f: json.dump(data, f)
class User(FastHttpUser):
    host = os.environ.get('BASE_URL', 'https://127.0.0.1:18443')
    insecure = True
    ssl_context_factory = staticmethod(lambda cafile=None: SSL_CONTEXT)
    concurrency = 10
    wait_time = constant_pacing(26)
    def on_start(self):
        self.vars = {'counter':'0', 'token':TOKEN}
    def transaction(self, name, offset):
        if time.monotonic() >= END: return
        counter = int(self.vars['counter']) + 1
        token = self.vars['token']
        stamp = datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='milliseconds').replace('+00:00','Z')
        value = random.randrange(1000000)
        self.vars.update(counter=str(counter), stamp=stamp,
                         encoded=base64.b64encode(f'{token}|{counter}|{stamp}|{value}'.encode()).decode())
        headers = {'User-Agent':'benchmark-client','Accept':'application/octet-stream','Accept-Encoding':'gzip'}
        with self.client.get(f'/request/{offset}', name=name+'-large', headers=headers | {'X-Bench-Encoded':self.vars['encoded'], 'X-Bench-User':str(id(self))}, catch_response=True) as r:
            body = r.text or ''
            match = PATTERN.search(body)
            self.vars['token'] = match[1] if match else ''
            if r.status_code != 200 or 'END-OF-PAYLOAD' not in body or self.vars['token'] != TOKEN:
                r.failure('status, payload, or extracted token assertion failed')
        gevent.sleep(.25)
        self.client.get(f'/request/{offset+1}', name=name+'-small4k', headers=headers)
        gevent.sleep(.25)
        self.client.get(f'/request/{offset+2}', name=name+'-small1k', headers=headers)
        pool = Pool(10)
        for i in range(10):
            pool.spawn(self.client.get, f'/request/{6+(offset//3)*10+i}',
                       name=f'{name}-asset{i+1:02d}', headers=headers)
        pool.join(raise_error=True)
    @task
    def iteration(self):
        self.transaction('T1',0)
        gevent.sleep(2.5)
        self.transaction('T2',3)
