> Historical: written when bt had YAML plans; YAML support was removed on 2026-11-17.

# Import scoreboard

`tools/corpus.py` on 2026-11-11: 440 JMX files, 92756 requests written.

| Files | Count | Share |
|---|---:|---:|
| Read and converted | 440 | 100% |
| Result passes `bt check` | 262 | 60% |
| Nothing left to review, convert or translate | 85 | 19% |
| Could not be read | 0 | 0% |

Scripts to translate: 2642 uses of 464 different scripts.

## Elements

Converted: written to the plan. Review: written, with a note. Pending: waits for the work package named. Unsupported: outside the engine. Ignored: has no meaning in a plan.

| Element | Files | Converted | Review | Pending | Unsupported | Ignored | Disabled | Package |
|---|---:|---:|---:|---:|---:|---:|---:|---|
| ThreadGroup | 432 | 686 | 474 | 0 | 0 | 0 | 852 |  |
| HTTPSamplerProxy | 380 | 92729 | 27 | 0 | 51 | 0 | 11546 |  |
| ResultCollector | 372 | 0 | 0 | 0 | 0 | 493 | 123 |  |
| TransactionController | 350 | 4814 | 2 | 0 | 0 | 0 | 338 |  |
| CookieManager | 347 | 441 | 6 | 0 | 0 | 0 | 29 |  |
| HeaderManager | 337 | 60492 | 0 | 0 | 0 | 0 | 2 |  |
| ConfigTestElement | 327 | 331 | 0 | 0 | 0 | 0 | 5 |  |
| RegexExtractor | 245 | 4183 | 1262 | 0 | 0 | 0 | 565 |  |
| ResponseAssertion | 243 | 1681 | 529 | 0 | 0 | 0 | 49 |  |
| JSR223Sampler | 207 | 0 | 1834 | 0 | 0 | 0 | 870 |  |
| TestAction | 181 | 2543 | 0 | 0 | 0 | 0 | 636 |  |
| LoopController | 167 | 1205 | 28 | 0 | 0 | 0 | 222 |  |
| CSVDataSet | 166 | 147 | 216 | 0 | 0 | 0 | 82 |  |
| ParallelController | 159 | 4927 | 0 | 0 | 0 | 0 | 167 |  |
| ModuleController | 158 | 0 | 0 | 1264 | 0 | 0 | 237 | WP2 |
| UniformRandomTimer | 156 | 2014 | 71 | 0 | 0 | 0 | 68 |  |
| TestFragmentController | 155 | 0 | 0 | 161 | 0 | 0 | 7 | WP2 |
| IfController | 145 | 687 | 444 | 0 | 0 | 0 | 186 |  |
| JSR223PostProcessor | 132 | 0 | 447 | 0 | 0 | 0 | 147 |  |
| JSR223PreProcessor | 113 | 0 | 361 | 0 | 0 | 0 | 9 |  |
| JSONPostProcessor | 105 | 546 | 223 | 0 | 0 | 0 | 89 |  |
| CounterConfig | 101 | 0 | 0 | 312 | 0 | 0 | 1 | WP5 |
| DNSCacheManager | 97 | 0 | 0 | 35 | 0 | 0 | 63 | WP1 |
| Arguments | 88 | 97 | 0 | 0 | 0 | 0 | 78 |  |
| ProxyControl | 86 | 0 | 0 | 0 | 0 | 21 | 66 |  |
| BackendListener | 85 | 0 | 0 | 0 | 0 | 58 | 37 |  |
| WhileController | 85 | 169 | 44 | 0 | 0 | 0 | 34 |  |
| ConstantThroughputTimer | 70 | 0 | 0 | 74 | 0 | 0 | 74 | WP3 |
| SwitchController | 58 | 0 | 0 | 116 | 0 | 0 | 28 | WP2 |
| ListenersSection | 55 | 0 | 0 | 0 | 0 | 55 | 0 |  |
| Scenario | 55 | 21 | 40 | 0 | 0 | 0 | 0 |  |
| BreakTestAiKnowledge | 34 | 0 | 0 | 0 | 0 | 29 | 5 |  |
| GaussianRandomTimer | 25 | 184 | 113 | 0 | 0 | 0 | 0 |  |
| XPath2Extractor | 21 | 0 | 57 | 0 | 0 | 0 | 92 |  |
| AuthManager | 20 | 0 | 0 | 21 | 0 | 0 | 1 | WP1 |
| RandomCSVDataSetConfig | 19 | 0 | 0 | 15 | 0 | 0 | 10 | WP5 |
| RandomController | 18 | 0 | 0 | 15 | 0 | 0 | 6 | WP2 |
| DebugSampler | 17 | 0 | 0 | 0 | 0 | 15 | 4 |  |
| ConstantTimer | 17 | 62 | 0 | 0 | 0 | 0 | 0 |  |
| DummySampler | 17 | 0 | 0 | 181 | 0 | 0 | 2 | WP2 |
| UDPSampler | 13 | 0 | 0 | 0 | 220 | 0 | 24 |  |
| RequestResponseWebSocketSampler | 12 | 0 | 0 | 0 | 90 | 0 | 9 |  |
| TestFragmentsSection | 12 | 0 | 0 | 12 | 0 | 0 | 0 | WP2 |
| OpenWebSocketSampler | 11 | 0 | 0 | 0 | 20 | 0 | 0 |  |
| Profile | 11 | 11 | 9 | 0 | 0 | 0 | 0 |  |
| UDPReceiverSampler | 11 | 0 | 0 | 0 | 81 | 0 | 1 |  |
| CacheManager | 10 | 0 | 0 | 10 | 0 | 0 | 0 | WP1 |
| SingleReadWebSocketSampler | 9 | 0 | 0 | 0 | 24 | 0 | 10 |  |
| SetupThreadGroup | 8 | 0 | 0 | 7 | 0 | 0 | 1 | WP2 |
| ForkController | 7 | 0 | 0 | 8 | 0 | 0 | 0 | WP2 |
| NonTestElementsSection | 7 | 0 | 0 | 0 | 0 | 7 | 0 |  |
| SseSampler | 6 | 0 | 0 | 0 | 6 | 0 | 0 |  |
| CloseWebSocketSampler | 6 | 0 | 0 | 0 | 12 | 0 | 0 |  |
| SingleWriteWebSocketSampler | 5 | 0 | 0 | 0 | 17 | 0 | 2 |  |
| ParallelSampler | 5 | 0 | 0 | 1 | 0 | 0 | 4 | WP2 |
| PingPongSampler | 4 | 0 | 0 | 0 | 6 | 0 | 0 |  |
| ForeachController | 3 | 0 | 0 | 3 | 0 | 0 | 1 | WP2 |
| WebSocketConnectSampler | 3 | 0 | 0 | 0 | 13 | 0 | 0 |  |
| CustomThreadGroup | 2 | 0 | 0 | 1 | 0 | 0 | 1 | WP3 |
| PingFrameFilter | 2 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| JSR223Assertion | 2 | 0 | 0 | 2 | 0 | 0 | 0 | WP4 |
| WebSocketSendWaitSampler | 2 | 0 | 0 | 0 | 20 | 0 | 0 |  |
| JDBCDataSource | 2 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| JDBCSampler | 2 | 0 | 0 | 0 | 3 | 0 | 3 |  |
| GenericController | 1 | 1 | 0 | 0 | 0 | 0 | 0 |  |
| HTTP2Sampler | 1 | 0 | 0 | 0 | 0 | 0 | 2 |  |
| OpenModelThreadGroup | 1 | 0 | 0 | 1 | 0 | 0 | 0 | WP3 |
| MailReaderSampler | 1 | 0 | 0 | 0 | 0 | 0 | 1 |  |
| SmtpSampler | 1 | 0 | 0 | 0 | 1 | 0 | 2 |  |
| JMSSampler | 1 | 0 | 0 | 0 | 2 | 0 | 0 |  |
| SubscriberSampler | 1 | 0 | 0 | 0 | 1 | 0 | 0 |  |
| WebSocketCloseSampler | 1 | 0 | 0 | 0 | 1 | 0 | 0 |  |
| WeightedSwitchController | 1 | 0 | 0 | 1 | 0 | 0 | 0 | WP2 |
| JSONPathAssertion | 1 | 4 | 0 | 0 | 0 | 0 | 2 |  |
| SizeAssertion | 1 | 0 | 0 | 1 | 0 | 0 | 0 | WP4 |

## JMeter functions left in plan text

| Function | Files | Uses |
|---|---:|---:|
| `__char` | 2 | 10328 |
| `__V` | 89 | 1829 |
| `__jm__<loop>__idx` | 60 | 1415 |
| `__urlencode` | 5 | 387 |
| `__time` | 15 | 363 |
| `__timeShift` | 31 | 161 |
| `__Random` | 17 | 94 |
| `__UUID` | 31 | 58 |
| `__P` | 22 | 22 |
| `__epochMilliSeconds` | 6 | 14 |
| `__substring` | 3 | 13 |
| `__RandomString` | 3 | 3 |
| `__isVarDefined` | 1 | 2 |
| `__lowercase` | 1 | 1 |

## `bt check` errors in converted plans

| Code | Files | Errors |
|---|---:|---:|
| `function` | 139 | 13190 |
| `regex` | 93 | 367 |
| `template` | 12 | 33 |
| `variable-name` | 13 | 26 |
| `missing-file` | 7 | 15 |
| `no-flows` | 8 | 8 |
| `no-base-url` | 2 | 4 |
| `duplicate-workload-name` | 1 | 1 |
