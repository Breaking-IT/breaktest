//! Which JMeter element is what. A converter exists for every kind except `Pending`,
//! `Ignored` and `OutOfScope`; a package that adds an engine feature moves its elements out
//! of `Pending` here and adds the conversion in `convert/`.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Sections and the test plan itself: only their children matter.
    Structure,
    ThreadGroup,
    Sampler,
    Controller,
    /// Applies to the requests in its scope: defaults, headers, cookies, variables, data.
    Config,
    Timer,
    PreProcessor,
    PostProcessor,
    Assertion,
    /// No meaning in a plan.
    Ignored,
    /// The engine feature is planned in the named work package.
    Pending(&'static str),
    /// Not HTTP, or otherwise outside the engine.
    OutOfScope,
    Unknown,
}

pub fn kind(class: &str) -> Kind {
    use Kind::*;
    match class {
        "TestPlan" | "ThreadGroupsSection" | "ScenariosSection" | "ProfilesSection" | "SharedProfile" | "Profile" | "Scenario" | "ScenarioWorkload" => Structure,
        "ThreadGroup" => ThreadGroup,
        "HTTPSamplerProxy" | "HTTPSampler" | "HTTPSampler2" | "JSR223Sampler" | "TestAction" => Sampler,
        "TransactionController" | "ParallelController" | "LoopController" | "IfController" | "WhileController" | "GenericController" => Controller,
        "ConfigTestElement" | "HeaderManager" | "CookieManager" | "Arguments" | "CSVDataSet" => Config,
        "ConstantTimer" | "UniformRandomTimer" | "GaussianRandomTimer" => Timer,
        "JSR223PreProcessor" | "BeanShellPreProcessor" => PreProcessor,
        "RegexExtractor" | "JSONPostProcessor" | "BoundaryExtractor" | "HtmlExtractor" | "XPathExtractor" | "XPath2Extractor" | "JSR223PostProcessor" | "BeanShellPostProcessor" => PostProcessor,
        "ResponseAssertion" | "JSONPathAssertion" | "DurationAssertion" => Assertion,

        "ResultCollector" | "BackendListener" | "Summariser" | "ProxyControl" | "RecordingController" | "ListenersSection" | "NonTestElementsSection" | "BreakTestAiKnowledge" | "DebugSampler" | "DebugPostProcessor"
        | "ResultSaver" | "StatVisualizer" | "MissingTestElement" => Ignored,

        // WP1 requests and connection settings
        "DNSCacheManager" | "AuthManager" | "CacheManager" | "KeystoreConfig" | "ClientCertificateConfig" => Pending("WP1"),
        // WP2 flow control
        "ModuleController" | "TestFragmentController" | "TestFragmentsSection" | "SwitchController" | "RandomController" | "RandomOrderController" | "InterleaveControl" | "OnceOnlyController" | "ThroughputController" | "RunTime"
        | "WeightedSwitchController" | "ForeachController" | "ForkController" | "SetupThreadGroup" | "PostThreadGroup" | "DummySampler" | "WaitForValue" | "IncludeController" | "CriticalSectionController"
        | "ParallelSampler" => Pending("WP2"),
        // WP3 workload
        "ConstantThroughputTimer" | "PreciseThroughputTimer" | "OpenModelThreadGroup" | "CustomThreadGroup" | "SyncTimer" => Pending("WP3"),
        // WP4 extract and assert
        "SizeAssertion" | "XPathAssertion" | "XPath2Assertion" | "JSR223Assertion" | "BeanShellAssertion" | "MD5HexAssertion" | "XMLAssertion" | "HTMLAssertion" | "ResultAction" => Pending("WP4"),
        // WP5 data and functions
        "CounterConfig" | "RandomVariableConfig" | "RandomCSVDataSetConfig" | "UserParameters" | "JSONDataSet" | "XMLDataSet" | "YAMLDataSet" | "PoissonRandomTimer" | "JSR223Timer" | "BeanShellTimer" => Pending("WP5"),
        "JSR223Listener" | "BeanShellListener" => Pending("WP6"),

        "UDPSampler" | "UDPReceiverSampler" | "JDBCSampler" | "JDBCDataSource" | "SmtpSampler" | "MailReaderSampler" | "JMSSampler" | "SubscriberSampler" | "PublisherSampler" | "HTTP2Sampler" | "SseSampler" | "SseCloseSampler"
        | "SseMatchController" | "FTPSampler" | "TCPSampler" | "LDAPSampler" | "JavaSampler" | "SystemSampler" | "AjpSampler" | "AccessLogSampler" | "BoltSampler" => OutOfScope,
        other if other.contains("WebSocket") || other.starts_with("PingPong") || other.starts_with("PingFrame") => OutOfScope,
        _ => Unknown,
    }
}
