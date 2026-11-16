import static io.gatling.javaapi.core.CoreDsl.*;
import static io.gatling.javaapi.http.HttpDsl.*;

import io.gatling.javaapi.core.*;
import io.gatling.javaapi.http.*;
import java.time.Duration;

/** Two page transactions with ten concurrent static resources each. */
public class MixedCpu extends Simulation {
  static final String BASE = System.getProperty("base", "https://127.0.0.1:18443");
  static final int USERS = Integer.getInteger("users", 4000);
  static final int LOOPS = Integer.getInteger("loops", 4);
  static final long RAMP = Long.getLong("ramp", 26);

  HttpProtocolBuilder protocol = http.baseUrl(BASE)
      .userAgentHeader("benchmark-client")
      .acceptHeader("application/octet-stream")
      .header("Accept-Encoding", "gzip")
      .enableHttp2()
      .maxConnectionsPerHost(10)
      .disableCaching()
      .disableFollowRedirect()
      .disableWarmUp();

  ChainBuilder transaction(String name, int offset) {
    HttpRequestActionBuilder[] assets = new HttpRequestActionBuilder[10];
    for (int i = 0; i < 10; i++) {
      assets[i] = http(name + String.format("-asset%02d", i+1))
          .get("/request/" + (6 + (offset/3)*10 + i));
    }
    return group(name).on(
            exec(session -> {
              int counter = session.contains("counter") ? Integer.parseInt(session.getString("counter")) + 1 : 1;
              String token = session.contains("token") ? session.getString("token") : "benchmark-token-0123456789";
              String stamp = java.time.format.DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'").withZone(java.time.ZoneOffset.UTC).format(java.time.Instant.now());
              int random = java.util.concurrent.ThreadLocalRandom.current().nextInt(1000000);
              String encoded = java.util.Base64.getEncoder().encodeToString((token + "|" + counter + "|" + stamp + "|" + random).getBytes(java.nio.charset.StandardCharsets.UTF_8));
              return session.set("counter", Integer.toString(counter)).set("stamp", stamp).set("encoded", encoded);
            }).exec(http(name+"-large").get("/request/"+offset).header("X-Bench-Encoded", "#{encoded}").header("X-Bench-User", session -> Long.toString(session.userId()))
              .check(status().is(200), substring("END-OF-PAYLOAD").exists(),
                     regex("token=(benchmark-token-[0-9]+)").is("benchmark-token-0123456789").saveAs("token")))
      .pause(Duration.ofMillis(250))
      .exec(http(name+"-small4k").get("/request/"+(offset+1)))
      .pause(Duration.ofMillis(250))
      .exec(http(name+"-small1k").get("/request/"+(offset+2)).resources(assets)));
  }
  ScenarioBuilder many = scenario("many")
    .repeat(LOOPS).on(
      pace(Duration.ofSeconds(26)).exec(transaction("T1",0))
      .pause(Duration.ofMillis(2500)).exec(transaction("T2",3)));

  {
    setUp(many.injectOpen(RAMP > 0 ? rampUsers(USERS).during(Duration.ofSeconds(RAMP)) : atOnceUsers(USERS)))
        .protocols(protocol)
        .maxDuration(Duration.ofSeconds(LOOPS * 26 + RAMP + 60));
  }
}
