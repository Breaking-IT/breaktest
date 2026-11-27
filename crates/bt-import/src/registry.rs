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
        "TestPlan"
        | "ThreadGroupsSection"
        | "ScenariosSection"
        | "ProfilesSection"
        | "SharedProfile"
        | "Profile"
        | "Scenario"
        | "ScenarioWorkload" => Structure,
        "ThreadGroup"
        | "SetupThreadGroup"
        | "PostThreadGroup"
        | "CustomThreadGroup"
        | "OpenModelThreadGroup" => ThreadGroup,
        "HTTPSamplerProxy" | "HTTPSampler" | "HTTPSampler2" | "JSR223Sampler" | "TestAction"
        | "DummySampler" | "UDPSampler" | "UDPReceiverSampler" => Sampler,
        // The BreakTest fork's WebSocket samplers; other WebSocket plugins stay out of scope.
        "WebSocketConnectSampler" | "WebSocketSendWaitSampler" | "WebSocketCloseSampler" => Sampler,
        "TransactionController"
        | "ParallelController"
        | "LoopController"
        | "IfController"
        | "WhileController"
        | "GenericController"
        | "ModuleController"
        | "SwitchController"
        | "RandomController"
        | "InterleaveControl"
        | "OnceOnlyController"
        | "ThroughputController"
        | "RunTime"
        | "ForeachController"
        | "WeightedSwitchController"
        | "RandomOrderController"
        | "IncludeController"
        | "CriticalSectionController"
        | "ForkController"
        | "ParallelSampler" => Controller,
        "DNSCacheManager"
        | "AuthManager"
        | "CacheManager"
        | "ConfigTestElement"
        | "HeaderManager"
        | "CookieManager"
        | "Arguments"
        | "CSVDataSet"
        | "CounterConfig"
        | "RandomVariableConfig"
        | "RandomCSVDataSetConfig"
        | "UserParameters" => Config,
        "ConstantTimer"
        | "UniformRandomTimer"
        | "GaussianRandomTimer"
        | "PoissonRandomTimer"
        | "ConstantThroughputTimer"
        | "PreciseThroughputTimer" => Timer,
        "JSR223PreProcessor" | "BeanShellPreProcessor" => PreProcessor,
        "RegexExtractor"
        | "JSONPostProcessor"
        | "BoundaryExtractor"
        | "HtmlExtractor"
        | "XPathExtractor"
        | "XPath2Extractor"
        | "JSR223PostProcessor"
        | "BeanShellPostProcessor" => PostProcessor,
        "ResponseAssertion" | "JSONPathAssertion" | "DurationAssertion" | "SizeAssertion"
        | "XPathAssertion" | "XPath2Assertion" | "JSR223Assertion" | "BeanShellAssertion" => {
            Assertion
        }

        "ResultCollector"
        | "BackendListener"
        | "Summariser"
        | "ProxyControl"
        | "RecordingController"
        | "ListenersSection"
        | "NonTestElementsSection"
        | "BreakTestAiKnowledge"
        | "DebugSampler"
        | "DebugPostProcessor"
        | "ResultSaver"
        | "StatVisualizer"
        | "MissingTestElement" => Ignored,

        // WP1 requests and connection settings
        "KeystoreConfig" | "ClientCertificateConfig" => Pending("WP1"),
        // WP2 flow control
        "TestFragmentController" | "TestFragmentsSection" | "WaitForValue" => Pending("WP2"),
        // WP3 workload
        "SyncTimer" => Pending("WP3"),
        // WP4 extract and assert
        "MD5HexAssertion" | "XMLAssertion" | "HTMLAssertion" | "ResultAction" => Pending("WP4"),
        // WP5 data and functions
        "JSONDataSet" | "XMLDataSet" | "YAMLDataSet" | "JSR223Timer" | "BeanShellTimer" => {
            Pending("WP5")
        }
        "JSR223Listener" | "BeanShellListener" => Pending("WP6"),

        "JDBCSampler" | "JDBCDataSource" | "SmtpSampler" | "MailReaderSampler" | "JMSSampler"
        | "SubscriberSampler" | "PublisherSampler" | "HTTP2Sampler" | "SseSampler"
        | "SseCloseSampler" | "SseMatchController" | "FTPSampler" | "TCPSampler"
        | "LDAPSampler" | "JavaSampler" | "SystemSampler" | "AjpSampler" | "AccessLogSampler"
        | "BoltSampler" => OutOfScope,
        other
            if other.contains("WebSocket")
                || other.starts_with("PingPong")
                || other.starts_with("PingFrame") =>
        {
            OutOfScope
        }
        _ => Unknown,
    }
}
