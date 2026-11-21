import static io.gatling.javaapi.core.CoreDsl.*;
import static io.gatling.javaapi.http.HttpDsl.*;
import io.gatling.javaapi.core.*;
import io.gatling.javaapi.http.*;
import io.netty.util.concurrent.ScheduledFuture;
import java.time.Duration;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

public class Capacity extends Simulation {
    final int users = Integer.getInteger("users");
    final boolean loaded = Boolean.getBoolean("loaded");
    final AtomicInteger active = new AtomicInteger(), peak = new AtomicInteger(),
        completed = new AtomicInteger(), finishedBranches = new AtomicInteger();

    // Each independently scheduled timer shares the owning session's Netty event loop.
    static final class Background implements Runnable {
        int ticks;
        ScheduledFuture<?> timer;
        public void run() { ticks++; }
    }

    public Capacity() {
        var scenario = scenario("capacity");
        var protocol = http.baseUrls(System.getProperty("base").split(",")).disableWarmUp().disableCaching();
        if (loaded) {
            var holds = new HttpRequestActionBuilder[6];
            for (int i = 0; i < holds.length; i++)
                holds[i] = http("hold").get("/hold/" + i).check(status().is(200));
            var flow = scenario.exec(session -> {
                Background[] tasks = new Background[5];
                for (int i = 0; i < tasks.length; i++) {
                    Background task = tasks[i] = new Background();
                    task.run();
                    task.timer = session.asScala().eventLoop().scheduleWithFixedDelay(
                        task, 250, 250, TimeUnit.MILLISECONDS);
                }
                return session.set("tasks", tasks);
            }).exec(http("start").get("/start").check(status().is(200)).resources(holds))
              .exec(session -> {
                  Background[] tasks = session.get("tasks");
                  for (Background task : tasks)
                      if (task.timer.cancel(false) && task.ticks > 1) finishedBranches.incrementAndGet();
                  completed.incrementAndGet();
                  return session;
              });
            setUp(flow.injectOpen(rampUsers(users).during(Duration.ofSeconds((users + 199L) / 200))))
                .protocols(protocol).maxDuration(Duration.ofMinutes(2))
                .assertions(details("hold").successfulRequests().count().is(6L * users),
                            global().failedRequests().count().is(0L));
        } else {
            var flow = scenario.exec(s -> {
                peak.accumulateAndGet(active.incrementAndGet(), Math::max);
                return s;
            }).pause(users > 6000000 ? 45 : users > 2000000 ? 12 : 3).exec(s -> {
                active.decrementAndGet();
                completed.incrementAndGet();
                return s;
            });
            setUp(flow.injectOpen(atOnceUsers(users))).protocols(protocol);
        }
    }
    @Override public void after() {
        if (completed.get() == users && (loaded ? finishedBranches.get() == 5 * users : peak.get() == users))
            System.out.println("CAPACITY VERIFIED");
    }
}
