import io.gatling.javaapi.core.*;
import io.gatling.javaapi.http.*;
import static io.gatling.javaapi.core.CoreDsl.*;
import static io.gatling.javaapi.http.HttpDsl.*;

public class BenchMartSimulation extends Simulation {
    private final HttpProtocolBuilder protocol = http.baseUrl("https://benchmart.breaktest.io");
    private final FeederBuilder<String> categories = csv("categories.csv").circular();

    private final ChainBuilder browse = exec(
        http("List products").get("/api/products")
            .queryParam("category", "#{category}")
            .header("Accept", "application/json")
            .check(status().is(200), jsonPath("$.products[0].id").saveAs("productId"))
    ).pause(1).exec(
        http("Product details").get("/api/products/#{productId}")
            .check(status().is(200), jsonPath("$.product.name").exists())
    );

    private final ScenarioBuilder shopper = scenario("Shopper")
        .feed(categories)
        .group("Browse catalog").on(browse);

    {
        setUp(shopper.injectOpen(atOnceUsers(1))).protocols(protocol);
    }
}
