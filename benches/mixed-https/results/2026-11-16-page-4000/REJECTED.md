# Rejected port-capacity pilot

The first full-size BreakTest pilot failed before other engines ran. The macOS ephemeral port
range was 49152–65535. Multiple destination ports did not avoid exhaustion: 10,774 connection
failures reported OS error 49 (Can't assign requested address), followed by 19 script counter
audit failures. This run is not accepted and must not be included in a comparison table.
The next attempt restores the original single-origin script and requires a wider port range.
