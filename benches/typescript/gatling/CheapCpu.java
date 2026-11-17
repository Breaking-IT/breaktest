import static io.gatling.javaapi.core.CoreDsl.*;
import static io.gatling.javaapi.http.HttpDsl.*;
import java.time.Duration;
import io.gatling.javaapi.core.*;
import io.gatling.javaapi.http.*;

/** Same fixed-loop, 100 ms paced, 256-byte native-check workload as cheap.py. */
public class CheapCpu extends Simulation {
  static final int USERS = Integer.getInteger("users", 1000);
  static final int LOOPS = Integer.getInteger("loops", 300);
  static final int RAMP = Integer.getInteger("ramp", 2);
  HttpProtocolBuilder protocol = http.baseUrl("http://127.0.0.1:18080")
      .disableCaching().disableFollowRedirect().disableWarmUp();
  ScenarioBuilder many = scenario("many").repeat(LOOPS).on(
      pace(Duration.ofMillis(100)).exec(http("GET").get("/data").check(status().is(200))));
  {
    setUp(many.injectOpen(RAMP > 0 ? rampUsers(USERS).during(Duration.ofSeconds(RAMP)) : atOnceUsers(USERS)))
        .protocols(protocol).maxDuration(Duration.ofSeconds(LOOPS / 10 + RAMP + 60));
  }
}
