import groovy.lang.Binding;
import groovy.lang.GroovyShell;
import groovy.lang.Script;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.CyclicBarrier;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import org.codehaus.groovy.runtime.InvokerHelper;

/**
 * The status quo: the Groovy script as BreakTest runs it through JSR223 with the compiled
 * script cache. The class is compiled once; every run creates a script object bound to the
 * user's variables, as the JSR223 engine does.
 *
 * Mirrors the modes and the JSON output of the Rust harness. There are no isolation models
 * here; the JVM is one VM with per-user bindings.
 */
public final class GroovyBench {
    public static final class Vars {
        private final Map<String, String> map = new HashMap<>();

        public void put(String key, Object value) {
            map.put(key, String.valueOf(value));
        }

        public String get(String key) {
            return map.get(key);
        }
    }

    public static final class Log {
        long lines;
        long bytes;

        public void info(Object message) {
            lines++;
            bytes += String.valueOf(message).length();
        }
    }

    public static final class Response {
        private final String body;

        Response(String body) {
            this.body = body;
        }

        public String getBody() {
            return body;
        }
    }

    static final class User {
        final Vars vars = new Vars();
        final Binding binding = new Binding();

        User(Log log, Response response) {
            binding.setVariable("vars", vars);
            binding.setVariable("log", log);
            binding.setVariable("response", response);
        }
    }

    static String mode = "check";
    static String script = "iban";
    static int users = 1000;
    static int threads = 4;
    static double duration = 15;
    static double warmup = 5;
    static Class<? extends Script> scriptClass;
    static String body;

    public static void main(String[] args) throws Exception {
        long mainStart = System.nanoTime();
        String scripts = "scripts";
        for (int i = 0; i + 1 < args.length; i += 2) {
            switch (args[i]) {
                case "--mode" -> mode = args[i + 1];
                case "--script" -> script = args[i + 1];
                case "--users" -> users = Integer.parseInt(args[i + 1]);
                case "--threads" -> threads = Integer.parseInt(args[i + 1]);
                case "--duration" -> duration = Double.parseDouble(args[i + 1]);
                case "--warmup" -> warmup = Double.parseDouble(args[i + 1]);
                case "--scripts" -> scripts = args[i + 1];
                case "--isolation", "--variant" -> { }
                default -> throw new IllegalArgumentException(args[i]);
            }
        }
        body = glueBody();
        String file = script.equals("glue") ? "glue.groovy" : "iban.groovy";
        long t = System.nanoTime();
        scriptClass = new GroovyShell().parse(Files.readString(Path.of(scripts, file)), "script.groovy").getClass();
        double compileUs = (System.nanoTime() - t) / 1e3;
        switch (mode) {
            case "check" -> check();
            case "startup" -> startup(mainStart, compileUs);
            case "memory" -> memory();
            case "throughput" -> throughput();
            case "fixed" -> fixed();
            default -> throw new IllegalArgumentException(mode);
        }
        System.exit(0);
    }

    static void exec(User user) {
        InvokerHelper.createScript(scriptClass, user.binding).run();
    }

    static String result(User user) {
        return user.vars.get(script.equals("glue") ? "orderRef" : "iban");
    }

    static String glueBody() {
        StringBuilder s = new StringBuilder(21000);
        s.append("{\"token\":\"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\",\"page\":1,\"items\":[");
        for (int i = 0; i < 112; i++) {
            if (i > 0) {
                s.append(',');
            }
            s.append(String.format(
                "{\"id\":%d,\"sku\":\"SKU-%06d\",\"name\":\"Product number %d in the catalogue\",\"price\":%d.%02d,\"stock\":%d,\"tags\":[\"new\",\"sale\",\"cat-%d\"],\"description\":\"A reasonably long description for product %d\"}",
                100000 + i, i, i, 5 + (i * 7) % 90, (i * 37) % 100, (i * 3) % 11, i % 9, i));
        }
        return s.append("]}").toString();
    }

    static void validate(String value) {
        if (value == null) {
            throw new IllegalStateException("no result");
        }
        if (script.equals("glue")) {
            if (!value.matches("order-100\\d{3}-9f86d081-\\d+\\.\\d{2}")) {
                throw new IllegalStateException("unexpected order reference: " + value);
            }
            return;
        }
        String compact = value.replace("　", "");
        if (value.length() - compact.length() != 3 || compact.length() != 18 || !compact.startsWith("NL")) {
            throw new IllegalStateException("unexpected shape: " + value);
        }
        String account = compact.substring(8);
        int eleven = 0;
        for (int i = 0; i < 10; i++) {
            eleven += (account.charAt(i) - '0') * (10 - i);
        }
        if (eleven % 11 != 0) {
            throw new IllegalStateException("account fails the eleven test: " + value);
        }
        String rearranged = compact.substring(4) + compact.substring(0, 4);
        int rem = 0;
        for (char c : rearranged.toCharArray()) {
            int n = Character.isDigit(c) ? c - '0' : c - 'A' + 10;
            rem = n < 10 ? (rem * 10 + n) % 97 : (rem * 100 + n) % 97;
        }
        if (rem != 1) {
            throw new IllegalStateException("check digits are wrong: " + value);
        }
    }

    // --- measurements ---------------------------------------------------------------------

    static long cpuTimeUs() {
        return ((com.sun.management.OperatingSystemMXBean) ManagementFactory.getOperatingSystemMXBean()).getProcessCpuTime() / 1000;
    }

    static long rssBytes() {
        try {
            Path status = Path.of("/proc/self/status");
            if (Files.exists(status)) {
                for (String line : Files.readAllLines(status)) {
                    if (line.startsWith("VmRSS:")) {
                        return Long.parseLong(line.replaceAll("[^0-9]", "")) * 1024;
                    }
                }
            }
            Process ps = new ProcessBuilder("ps", "-o", "rss=", "-p", Long.toString(ProcessHandle.current().pid())).start();
            String out = new String(ps.getInputStream().readAllBytes()).trim();
            return Long.parseLong(out) * 1024;
        } catch (Exception e) {
            return 0;
        }
    }

    static long heapUsed() {
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }

    static StringBuilder report() {
        return new StringBuilder("{\"engine\":\"groovy\",\"variant\":\"\",\"mode\":\"").append(mode)
            .append("\",\"script\":\"").append(script).append("\",\"isolation\":\"jvm\",\"users\":").append(users)
            .append(",\"threads\":").append(threads);
    }

    static void num(StringBuilder r, String key, double value) {
        r.append(",\"").append(key).append("\":").append(String.format(java.util.Locale.ROOT, value == Math.rint(value) ? "%.0f" : "%.3f", value));
    }

    static int[] split() {
        int[] out = new int[threads];
        for (int t = 0; t < threads; t++) {
            out[t] = users / threads + (t < users % threads ? 1 : 0);
        }
        return out;
    }

    static List<User> newUsers(int n) {
        Log log = new Log();
        Response response = new Response(body);
        List<User> list = new ArrayList<>(n);
        for (int i = 0; i < n; i++) {
            list.add(new User(log, response));
        }
        return list;
    }

    // --- modes ----------------------------------------------------------------------------

    static void check() {
        List<User> list = newUsers(3);
        java.util.Set<String> distinct = new java.util.HashSet<>();
        String sample = null;
        for (int round = 0; round < 200; round++) {
            for (User user : list) {
                exec(user);
                String value = result(user);
                validate(value);
                distinct.add(value);
                if (sample == null) {
                    sample = value;
                }
            }
        }
        if (distinct.size() < 50) {
            throw new IllegalStateException("only " + distinct.size() + " distinct results");
        }
        StringBuilder r = report();
        r.append(",\"sample\":\"").append(sample).append('"');
        num(r, "distinct", distinct.size());
        System.out.println(r.append('}'));
    }

    static void startup(long mainStart, double compileUs) {
        User user = newUsers(1).get(0);
        long t = System.nanoTime();
        exec(user);
        double first = (System.nanoTime() - t) / 1e3;
        double sinceMain = (System.nanoTime() - mainStart) / 1e3;
        double nowEpochNs = System.currentTimeMillis() * 1e6;
        t = System.nanoTime();
        exec(user);
        double second = (System.nanoTime() - t) / 1e3;
        validate(result(user));
        StringBuilder r = report();
        num(r, "init_us", compileUs);
        num(r, "first_exec_us", first);
        num(r, "second_exec_us", second);
        num(r, "main_to_first_result_us", sinceMain);
        String t0 = System.getenv("BENCH_T0_NS");
        if (t0 != null) {
            num(r, "spawn_to_first_result_us", (nowEpochNs - Double.parseDouble(t0)) / 1e3);
        }
        num(r, "rss_bytes", rssBytes());
        System.out.println(r.append('}'));
    }

    static void memory() throws Exception {
        long rssBefore = rssBytes();
        long t = System.nanoTime();
        List<User> list = newUsers(users);
        for (User user : list) {
            exec(user);
        }
        double createUs = (System.nanoTime() - t) / 1e3 / users;
        long rssCreated = rssBytes();
        long heapCreated = heapUsed();
        int[] parts = split();
        Thread[] workers = new Thread[threads];
        int from = 0;
        for (int w = 0; w < threads; w++) {
            List<User> mine = list.subList(from, from + parts[w]);
            from += parts[w];
            workers[w] = new Thread(() -> {
                for (int round = 0; round < 20; round++) {
                    for (User user : mine) {
                        exec(user);
                    }
                }
            });
            workers[w].start();
        }
        for (Thread w : workers) {
            w.join();
        }
        long rssSteady = rssBytes();
        long heapSteady = heapUsed();
        System.gc();
        long rssGc = rssBytes();
        long heapGc = heapUsed();
        validate(result(list.get(users - 1)));
        StringBuilder r = report();
        num(r, "rss_before_bytes", rssBefore);
        num(r, "rss_created_bytes", rssCreated);
        num(r, "rss_steady_bytes", rssSteady);
        num(r, "rss_after_gc_bytes", rssGc);
        num(r, "peak_rss_bytes", Math.max(rssSteady, Math.max(rssCreated, rssGc)));
        num(r, "rss_per_user_created_bytes", (double) (rssCreated - rssBefore) / users);
        num(r, "rss_per_user_steady_bytes", (double) (rssSteady - rssBefore) / users);
        num(r, "heap_created_bytes", heapCreated);
        num(r, "heap_steady_bytes", heapSteady);
        num(r, "heap_after_gc_bytes", heapGc);
        num(r, "create_us_per_user", createUs);
        System.out.println(r.append('}'));
    }

    static void throughput() throws Exception {
        AtomicBoolean stop = new AtomicBoolean();
        AtomicLong[] counters = new AtomicLong[threads];
        CyclicBarrier ready = new CyclicBarrier(threads + 1);
        int[] latencies = new int[20000];
        int[] parts = split();
        Thread[] workers = new Thread[threads];
        for (int w = 0; w < threads; w++) {
            int index = w;
            counters[w] = new AtomicLong();
            List<User> mine = newUsers(Math.max(1, parts[w]));
            workers[w] = new Thread(() -> {
                try {
                    ready.await();
                } catch (Exception e) {
                    throw new IllegalStateException(e);
                }
                int u = 0;
                while (!stop.get()) {
                    for (int i = 0; i < 32; i++) {
                        exec(mine.get(u));
                        u = u + 1 == mine.size() ? 0 : u + 1;
                    }
                    counters[index].addAndGet(32);
                }
                if (index == 0) {
                    for (int i = 0; i < latencies.length; i++) {
                        long t = System.nanoTime();
                        exec(mine.get(u));
                        latencies[i] = (int) Math.min(Integer.MAX_VALUE, System.nanoTime() - t);
                        u = u + 1 == mine.size() ? 0 : u + 1;
                    }
                }
                validate(result(mine.get(0)));
            });
            workers[w].start();
        }
        ready.await();
        Thread.sleep((long) (warmup * 1000));
        long n0 = total(counters);
        long cpu0 = cpuTimeUs();
        long t0 = System.nanoTime();
        Thread.sleep((long) (duration * 1000));
        long n1 = total(counters);
        long cpu1 = cpuTimeUs();
        double wall = (System.nanoTime() - t0) / 1e9;
        long rss = rssBytes();
        stop.set(true);
        for (Thread w : workers) {
            w.join();
        }
        Arrays.sort(latencies);
        double execs = n1 - n0;
        StringBuilder r = report();
        num(r, "execs", execs);
        num(r, "execs_per_s", execs / wall);
        num(r, "ns_per_exec", wall * 1e9 * threads / execs);
        num(r, "cpu_us_per_exec", (cpu1 - cpu0) / execs);
        num(r, "p50_ns", latencies[latencies.length / 2]);
        num(r, "p99_ns", latencies[(int) (latencies.length * 0.99)]);
        num(r, "rss_bytes", rss);
        System.out.println(r.append('}'));
    }

    static long total(AtomicLong[] counters) {
        long sum = 0;
        for (AtomicLong c : counters) {
            sum += c.get();
        }
        return sum;
    }

    static void fixed() throws Exception {
        final int ticks = 100;
        final long tickNs = 10_000_000L;
        AtomicBoolean stop = new AtomicBoolean();
        AtomicLong counter = new AtomicLong();
        AtomicLong lateTicks = new AtomicLong();
        CyclicBarrier ready = new CyclicBarrier(threads + 1);
        int[] parts = split();
        Thread[] workers = new Thread[threads];
        for (int w = 0; w < threads; w++) {
            int index = w;
            int n = parts[w];
            List<User> mine = newUsers(Math.max(1, n));
            List<List<User>> slots = new ArrayList<>();
            for (int s = 0; s < ticks; s++) {
                slots.add(new ArrayList<>());
            }
            for (int u = 0; u < n; u++) {
                slots.get(u * ticks / n).add(mine.get(u));
            }
            workers[w] = new Thread(() -> {
                try {
                    ready.await();
                    long start = System.nanoTime() + tickNs * index / threads;
                    long k = 0;
                    while (!stop.get()) {
                        long due = start + tickNs * k;
                        long now = System.nanoTime();
                        if (due > now) {
                            java.util.concurrent.locks.LockSupport.parkNanos(due - now);
                        } else if (now - due > tickNs) {
                            lateTicks.incrementAndGet();
                        }
                        List<User> slot = slots.get((int) (k % ticks));
                        for (User user : slot) {
                            exec(user);
                        }
                        counter.addAndGet(slot.size());
                        k++;
                    }
                } catch (Exception e) {
                    throw new IllegalStateException(e);
                }
            });
            workers[w].start();
        }
        ready.await();
        Thread.sleep((long) (warmup * 1000));
        long n0 = counter.get();
        long cpu0 = cpuTimeUs();
        long late0 = lateTicks.get();
        long t0 = System.nanoTime();
        Thread.sleep((long) (duration * 1000));
        long n1 = counter.get();
        long cpu1 = cpuTimeUs();
        long late1 = lateTicks.get();
        double wall = (System.nanoTime() - t0) / 1e9;
        long rss = rssBytes();
        stop.set(true);
        for (Thread w : workers) {
            w.join();
        }
        double execs = n1 - n0;
        StringBuilder r = report();
        num(r, "execs", execs);
        num(r, "execs_per_s", execs / wall);
        num(r, "cpu_us_per_exec", (cpu1 - cpu0) / execs);
        num(r, "cpu_cores", (cpu1 - cpu0) / 1e6 / wall);
        num(r, "late_ticks", late1 - late0);
        num(r, "rss_bytes", rss);
        num(r, "peak_rss_bytes", rss);
        System.out.println(r.append('}'));
    }
}
