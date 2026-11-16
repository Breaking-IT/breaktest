import static io.gatling.javaapi.core.CoreDsl.*;
import static io.gatling.javaapi.http.HttpDsl.*;

import io.gatling.javaapi.core.*;
import io.gatling.javaapi.http.*;
import java.time.Duration;

/** Many users, each one HTTPS GET per second on its own keep-alive connection. */
public class Users extends Simulation {
  static final String BASE = System.getProperty("base", "https://127.0.0.1:18443");
  static final int USERS = Integer.getInteger("users", 2500);
  static final long SECONDS = Long.getLong("seconds", 30);
  static final long RAMP = Long.getLong("ramp", 0);
  /** All users stop at the same moment, `seconds` after the first one started (as k6 and bt),
   *  also those started late in a ramp. Set by the first user, not at class load, which comes
   *  before the JVM and Gatling have finished starting. */
  static final java.util.concurrent.atomic.AtomicLong END = new java.util.concurrent.atomic.AtomicLong();

  static long end() {
    END.compareAndSet(0, System.currentTimeMillis() + SECONDS * 1000);
    return END.get();
  }

  HttpProtocolBuilder protocol = http.baseUrl(BASE)
      .userAgentHeader("benchmark-client")
      .acceptHeader("application/octet-stream")
      .header("Accept-Encoding", "gzip")
      .disableCaching()
      .disableFollowRedirect()
      .disableWarmUp();

  ScenarioBuilder many = scenario("many")
      // `during` re-evaluates its duration on every pass, counted from the loop's start, so an
      // expression for the time left would stop users halfway; loop on the end time instead.
      .asLongAs(session -> System.currentTimeMillis() < end(), "i", false)
       .on(pace(Duration.ofSeconds(1))
          .doIf(session -> System.currentTimeMillis() < end()).then(
            exec(session -> {
              int counter = session.contains("counter") ? Integer.parseInt(session.getString("counter")) + 1 : 1;
              String token = session.contains("token") ? session.getString("token") : "benchmark-token-0123456789";
              String stamp = java.time.format.DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'").withZone(java.time.ZoneOffset.UTC).format(java.time.Instant.now());
              int random = java.util.concurrent.ThreadLocalRandom.current().nextInt(1000000);
              String encoded = java.util.Base64.getEncoder().encodeToString((token + "|" + counter + "|" + stamp + "|" + random).getBytes(java.nio.charset.StandardCharsets.UTF_8));
              return session.set("counter", Integer.toString(counter)).set("stamp", stamp).set("encoded", encoded);
            }).exec(http("Request").get("/request/0")
              .check(status().is(200), substring("END-OF-PAYLOAD").exists(),
                     regex("token=(benchmark-token-[0-9]+)").is("benchmark-token-0123456789").saveAs("token")))));

  {
    setUp(many.injectOpen(RAMP > 0 ? rampUsers(USERS).during(Duration.ofSeconds(RAMP)) : atOnceUsers(USERS)))
        .protocols(protocol)
        .maxDuration(Duration.ofSeconds(SECONDS + 5))
        .assertions(global().failedRequests().count().is(0L));
  }
}
