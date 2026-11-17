> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Import scoreboard

`tools/corpus.py` on 2026-11-12: 440 JMX files, 137999 requests written.

| Files | Count | Share |
|---|---:|---:|
| Read and converted | 440 | 100% |
| Result passes `bt check` | 378 | 86% |
| Nothing left to review, convert or translate | 114 | 26% |
| Could not be read | 0 | 0% |

Scripts to translate: 6238 uses of 631 different scripts.

## Elements

Converted: written to the plan. Review: written, with a note. Pending: waits for the work package named. Unsupported: outside the engine. Ignored: has no meaning in a plan.

| Element | Files | Converted | Review | Pending | Unsupported | Ignored | Disabled | Package |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| ThreadGroup | 432 | 758 | 402 | 0 | 0 | 0 | 852 |  |
| HTTPSamplerProxy | 394 | 121764 | 34 | 0 | 51 | 0 | 16354 |  |
| ResultCollector | 372 | 0 | 0 | 0 | 0 | 496 | 123 |  |
| TransactionController | 368 | 6928 | 27 | 0 | 0 | 0 | 372 |  |
| CookieManager | 347 | 441 | 10 | 0 | 0 | 0 | 29 |  |
| HeaderManager | 339 | 82565 | 0 | 0 | 0 | 0 | 2 |  |
| ConfigTestElement | 327 | 331 | 0 | 0 | 0 | 0 | 5 |  |
| ResponseAssertion | 267 | 4235 | 0 | 0 | 0 | 0 | 125 |  |
| RegexExtractor | 264 | 12666 | 28 | 0 | 0 | 0 | 2369 |  |
| JSR223Sampler | 211 | 0 | 2691 | 0 | 0 | 0 | 1332 |  |
| TestAction | 196 | 2737 | 0 | 0 | 0 | 0 | 638 |  |
| IfController | 179 | 2554 | 139 | 0 | 0 | 0 | 450 |  |
| LoopController | 176 | 2065 | 35 | 0 | 0 | 0 | 249 |  |
| UniformRandomTimer | 171 | 2206 | 0 | 0 | 0 | 0 | 68 |  |
| JSR223PostProcessor | 169 | 0 | 1438 | 0 | 0 | 0 | 998 |  |
| ParallelController | 167 | 5178 | 0 | 0 | 0 | 0 | 167 |  |
| CSVDataSet | 166 | 218 | 145 | 0 | 0 | 0 | 82 |  |
| TestFragmentController | 163 | 170 | 0 | 0 | 0 | 0 | 7 |  |
| JSR223PreProcessor | 162 | 0 | 641 | 0 | 0 | 0 | 192 |  |
| ModuleController | 158 | 1094 | 609 | 0 | 0 | 0 | 237 |  |
| JSONPostProcessor | 154 | 1144 | 0 | 0 | 0 | 0 | 199 |  |
| CounterConfig | 119 | 446 | 3 | 0 | 0 | 0 | 1 |  |
| WhileController | 118 | 395 | 29 | 0 | 0 | 0 | 36 |  |
| ConstantThroughputTimer | 111 | 319 | 14 | 0 | 0 | 0 | 115 |  |
| DNSCacheManager | 99 | 7 | 28 | 0 | 0 | 0 | 65 |  |
| GenericController | 90 | 551 | 0 | 0 | 0 | 0 | 29 |  |
| Arguments | 88 | 97 | 0 | 0 | 0 | 0 | 78 |  |
| ProxyControl | 86 | 0 | 0 | 0 | 0 | 21 | 66 |  |
| BackendListener | 85 | 0 | 0 | 0 | 0 | 58 | 37 |  |
| SwitchController | 59 | 117 | 0 | 0 | 0 | 0 | 28 |  |
| ListenersSection | 55 | 0 | 0 | 0 | 0 | 55 | 0 |  |
| Scenario | 55 | 26 | 35 | 0 | 0 | 0 | 0 |  |
| DebugSampler | 49 | 0 | 0 | 0 | 0 | 40 | 28 |  |
| AuthManager | 38 | 8 | 99 | 0 | 0 | 0 | 2 |  |
| BreakTestAiKnowledge | 34 | 0 | 0 | 0 | 0 | 29 | 5 |  |
| GaussianRandomTimer | 25 | 184 | 129 | 0 | 0 | 0 | 0 |  |
| ConstantTimer | 25 | 381 | 0 | 0 | 0 | 0 | 0 |  |
| XPath2Extractor | 21 | 57 | 0 | 0 | 0 | 0 | 92 |  |
| ForkController | 20 | 71 | 0 | 0 | 0 | 0 | 0 |  |
| RandomCSVDataSetConfig | 19 | 0 | 15 | 0 | 0 | 0 | 10 |  |
| RandomController | 18 | 15 | 0 | 0 | 0 | 0 | 6 |  |
| OpenWebSocketSampler | 17 | 0 | 0 | 0 | 33 | 0 | 0 |  |
| DummySampler | 17 | 0 | 185 | 0 | 0 | 0 | 2 |  |
| RequestResponseWebSocketSampler | 14 | 0 | 0 | 0 | 109 | 0 | 9 |  |
| ParallelSampler | 14 | 25 | 0 | 0 | 0 | 0 | 4 |  |
| UDPSampler | 13 | 0 | 0 | 0 | 220 | 0 | 24 |  |
| SingleReadWebSocketSampler | 12 | 0 | 0 | 0 | 30 | 0 | 10 |  |
| Profile | 11 | 11 | 9 | 0 | 0 | 0 | 0 |  |
| UDPReceiverSampler | 11 | 0 | 0 | 0 | 81 | 0 | 1 |  |
| SingleWriteWebSocketSampler | 10 | 0 | 0 | 0 | 25 | 0 | 8 |  |
| CacheManager | 10 | 0 | 10 | 0 | 0 | 0 | 0 |  |
| SetupThreadGroup | 8 | 0 | 7 | 0 | 0 | 0 | 1 |  |
| NonTestElementsSection | 7 | 0 | 0 | 0 | 0 | 7 | 0 |  |
| SseSampler | 6 | 0 | 0 | 0 | 6 | 0 | 0 |  |
| CloseWebSocketSampler | 6 | 0 | 0 | 0 | 12 | 0 | 0 |  |
| PingPongSampler | 4 | 0 | 0 | 0 | 6 | 0 | 0 |  |
| WaitForValue | 3 | 0 | 0 | 3 | 0 | 0 | 0 | WP2 |
| ForeachController | 3 | 3 | 0 | 0 | 0 | 0 | 1 |  |
| WebSocketConnectSampler | 3 | 0 | 0 | 0 | 13 | 0 | 0 |  |
| CustomThreadGroup | 2 | 1 | 0 | 0 | 0 | 0 | 1 |  |
| PingFrameFilter | 2 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| JSR223Assertion | 2 | 0 | 2 | 0 | 0 | 0 | 0 |  |
| WebSocketSendWaitSampler | 2 | 0 | 0 | 0 | 20 | 0 | 0 |  |
| JDBCDataSource | 2 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| JDBCSampler | 2 | 0 | 0 | 0 | 3 | 0 | 3 |  |
| BoundaryExtractor | 2 | 2 | 0 | 0 | 0 | 0 | 0 |  |
| WebSocketSampler | 1 | 0 | 0 | 0 | 1 | 0 | 0 |  |
| HTTP2Sampler | 1 | 0 | 0 | 0 | 0 | 0 | 2 |  |
| OpenModelThreadGroup | 1 | 1 | 0 | 0 | 0 | 0 | 0 |  |
| MailReaderSampler | 1 | 0 | 0 | 0 | 0 | 0 | 1 |  |
| SmtpSampler | 1 | 0 | 0 | 0 | 1 | 0 | 2 |  |
| JMSSampler | 1 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| SubscriberSampler | 1 | 0 | 0 | 0 | 1 | 0 | 0 |  |
| WebSocketCloseSampler | 1 | 0 | 0 | 0 | 1 | 0 | 0 |  |
| WeightedSwitchController | 1 | 0 | 1 | 0 | 0 | 0 | 0 |  |
| JSONPathAssertion | 1 | 4 | 0 | 0 | 0 | 0 | 2 |  |
| MissingTestElement | 1 | 0 | 0 | 0 | 0 | 0 | 1 |  |
| SizeAssertion | 1 | 0 | 1 | 0 | 0 | 0 | 0 |  |

## JMeter functions left in plan text

| Function | Files | Uses |
|---|---:|---:|
| `__groovy` | 7 | 12 |
| `__timeShift` | 1 | 3 |

## `bt check` errors in converted plans

| Code | Files | Errors |
|---|---:|---:|
| `missing-file` | 19 | 90 |
| `template` | 12 | 32 |
| `variable-name` | 13 | 26 |
| `unknown-fragment` | 7 | 12 |
| `no-flows` | 8 | 8 |
| `no-base-url` | 3 | 6 |
| `function` | 1 | 3 |
