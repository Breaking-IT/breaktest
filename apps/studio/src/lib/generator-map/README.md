The cloud preview uses the same offline map as BreakTest Cloud's
`frontend/src/components/locationMap`. The land, borders and lakes in
`worldLand.json` come from public-domain Natural Earth 1:50m data via
[world-atlas 2.0.2](https://github.com/topojson/world-atlas) and
[Natural Earth lakes](https://github.com/nvkelso/natural-earth-vector/blob/master/geojson/ne_50m_lakes.geojson).
Paths use tenths of a unit in the 900 × 375 viewBox.

`regions.json` is an illustrative snapshot of Cloud's FARGATE_REGIONS
catalog with approximate city labels and coordinates from regionCoordinates.js.
The preview makes no network requests. Future provisioning must check region
availability for the chosen account and hosting option.
