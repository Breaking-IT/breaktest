The region selector uses the same offline map as BreakTest Cloud's
`frontend/src/components/locationMap`. The land, borders and lakes in
`worldLand.json` come from public-domain Natural Earth 1:50m data via
[world-atlas 2.0.2](https://github.com/topojson/world-atlas) and
[Natural Earth lakes](https://github.com/nvkelso/natural-earth-vector/blob/master/geojson/ne_50m_lakes.geojson).
Paths use tenths of a unit in the 900 × 375 viewBox.

`regions.json` is the shared Studio and native EC2 region allowlist. It uses
approximate city coordinates from BreakTest Cloud. Keep only mapped regions
that offer C8g in the [AWS region table](https://docs.aws.amazon.com/ec2/latest/instancetypes/ec2-instance-regions.html)
and have a BreakTest Marketplace release. Studio verifies image access for the selected account at runtime.

The two size fields are estimates in USD per Linux On-Demand instance-hour
from the [Vantage EC2 pricing dataset](https://instances.vantage.sh/instances.json)
(`pricing[region].linux.ondemand`, December 2026). Check the latest prices and
both sizes before adding a region. The map makes no requests to a tile provider.
