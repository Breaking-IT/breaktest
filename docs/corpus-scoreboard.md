# TypeScript import scoreboard

`tools/corpus.py` on 2026-11-17: 441 JMX files, 138111 requests written.

| Files | Count | Share |
|---|---:|---:|
| Read and converted | 433 | 98% |
| Result passes `bt check` | 379 | 86% |
| Nothing left to review, convert or translate | 116 | 26% |
| Could not be read | 8 | 2% |

Scripts to translate: 6247 uses of 636 different scripts.

## Elements

Converted: written to the project. Review: written, with a note. Pending: waits for the work package named. Unsupported: outside the engine. Ignored: has no meaning in a project.

| Element | Files | Converted | Review | Pending | Unsupported | Ignored | Disabled | Package |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| ThreadGroup | 433 | 764 | 402 | 0 | 0 | 0 | 852 |  |
| HTTPSamplerProxy | 395 | 121872 | 34 | 0 | 51 | 0 | 16354 |  |
| ResultCollector | 372 | 0 | 0 | 0 | 0 | 496 | 123 |  |
| TransactionController | 369 | 6933 | 27 | 0 | 0 | 0 | 373 |  |
| CookieManager | 347 | 441 | 10 | 0 | 0 | 0 | 29 |  |
| HeaderManager | 340 | 82566 | 0 | 0 | 0 | 0 | 2 |  |
| ConfigTestElement | 328 | 333 | 0 | 0 | 0 | 0 | 5 |  |
| ResponseAssertion | 268 | 4244 | 0 | 0 | 0 | 0 | 125 |  |
| RegexExtractor | 265 | 12675 | 28 | 0 | 0 | 0 | 2369 |  |
| JSR223Sampler | 212 | 0 | 2693 | 0 | 0 | 0 | 1332 |  |
| TestAction | 196 | 2737 | 0 | 0 | 0 | 0 | 638 |  |
| IfController | 180 | 2555 | 139 | 0 | 0 | 0 | 450 |  |
| LoopController | 177 | 2066 | 35 | 0 | 0 | 0 | 250 |  |
| UniformRandomTimer | 171 | 2206 | 0 | 0 | 0 | 0 | 68 |  |
| JSR223PostProcessor | 170 | 0 | 1440 | 0 | 0 | 0 | 998 |  |
| CSVDataSet | 167 | 219 | 145 | 0 | 0 | 0 | 82 |  |
| ParallelController | 167 | 5178 | 0 | 0 | 0 | 0 | 167 |  |
| TestFragmentController | 164 | 172 | 0 | 0 | 0 | 0 | 7 |  |
| JSR223PreProcessor | 163 | 0 | 642 | 0 | 0 | 0 | 192 |  |
| ModuleController | 159 | 1105 | 611 | 0 | 0 | 0 | 237 |  |
| JSONPostProcessor | 154 | 1144 | 0 | 0 | 0 | 0 | 199 |  |
| CounterConfig | 119 | 446 | 3 | 0 | 0 | 0 | 1 |  |
| WhileController | 118 | 395 | 29 | 0 | 0 | 0 | 36 |  |
| ConstantThroughputTimer | 111 | 319 | 14 | 0 | 0 | 0 | 115 |  |
| DNSCacheManager | 99 | 7 | 28 | 0 | 0 | 0 | 65 |  |
| GenericController | 91 | 572 | 0 | 0 | 0 | 0 | 29 |  |
| Arguments | 89 | 98 | 0 | 0 | 0 | 0 | 78 |  |
| BackendListener | 85 | 0 | 0 | 0 | 0 | 58 | 37 |  |
| ProxyControl | 85 | 0 | 0 | 0 | 0 | 20 | 66 |  |
| SwitchController | 59 | 117 | 0 | 0 | 0 | 0 | 28 |  |
| ListenersSection | 56 | 0 | 0 | 0 | 0 | 56 | 0 |  |
| Scenario | 56 | 22 | 40 | 0 | 0 | 0 | 0 |  |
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
| Profile | 12 | 12 | 9 | 0 | 0 | 0 | 0 |  |
| UDPReceiverSampler | 11 | 0 | 0 | 0 | 81 | 0 | 1 |  |
| SingleWriteWebSocketSampler | 10 | 0 | 0 | 0 | 25 | 0 | 8 |  |
| CacheManager | 10 | 0 | 0 | 0 | 10 | 0 | 0 |  |
| SetupThreadGroup | 9 | 0 | 7 | 0 | 0 | 0 | 2 |  |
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
| YAMLDataSet | 2 | 0 | 0 | 1 | 0 | 0 | 1 | WP5 |
| WebSocketSendWaitSampler | 2 | 0 | 0 | 0 | 20 | 0 | 0 |  |
| JDBCDataSource | 2 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| JDBCSampler | 2 | 0 | 0 | 0 | 3 | 0 | 3 |  |
| BoundaryExtractor | 2 | 2 | 0 | 0 | 0 | 0 | 0 |  |
| WebSocketSampler | 1 | 0 | 0 | 0 | 1 | 0 | 0 |  |
| HTTP2Sampler | 1 | 0 | 0 | 0 | 0 | 0 | 2 |  |
| JSONDataSet | 1 | 0 | 0 | 1 | 0 | 0 | 0 | WP5 |
| XMLDataSet | 1 | 0 | 0 | 1 | 0 | 0 | 0 | WP5 |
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

## JMeter functions left in project text

| Function | Files | Uses |
|---|---:|---:|
| `__groovy` | 7 | 12 |
| `__longSum` | 1 | 4 |
| `__timeShift` | 1 | 3 |

## `bt check` errors in converted projects

| Code | Files | Errors |
|---|---:|---:|
| `missing-file` | 19 | 34 |
| `no-flows` | 28 | 28 |
| `unknown-flow` | 7 | 7 |
