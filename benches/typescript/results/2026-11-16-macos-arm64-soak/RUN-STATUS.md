# Interrupted early soak

Stopped early after identifying that the harness allowed only15seconds beyond
nominal pacing for18million finite requests. Small per-iteration scheduling drift
can exceed that allowance over30minutes, causing unwanted forced cancellation.
The replacement retains the exact18million requests and100ms pacing, with10percent
plus15seconds deadline headroom, and uses the actual final600seconds for the last
RSS window. This interrupted run is not acceptance evidence.
