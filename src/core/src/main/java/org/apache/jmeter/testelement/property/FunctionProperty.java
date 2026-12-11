/*
 * Licensed to the Apache Software Foundation (ASF) under one or more
 * contributor license agreements.  See the NOTICE file distributed with
 * this work for additional information regarding copyright ownership.
 * The ASF licenses this file to you under the Apache License, Version 2.0
 * (the "License"); you may not use this file except in compliance with
 * the License.  You may obtain a copy of the License at
 *
 * http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

package org.apache.jmeter.testelement.property;

import org.apache.jmeter.engine.util.CompoundVariable;
import org.apache.jmeter.functions.Function;
import org.apache.jmeter.functions.InvalidVariableException;
import org.apache.jmeter.testelement.TestElement;
import org.apache.jmeter.threads.JMeterContext;
import org.apache.jmeter.threads.JMeterContextService;
import org.apache.jmeter.util.JMeterUtils;

/**
 * Class that implements the Function property
 */
public class FunctionProperty extends AbstractProperty {
    private static final long serialVersionUID = 233L;
    private static final boolean FUNCTION_CACHE_PER_ITERATION =
            JMeterUtils.getPropDefault("function.cache.per.iteration", false);

    private transient CompoundVariable function;

    private int testIteration = -1;

    /**
     * The cache will be removed in the subsequent releases.
     * For now, it is kept for backward compatibility.
     */
    private String cacheValue;

    private String overrideValue;

    /**
     * The single function held by {@link #function} when it is stable
     * (see {@link Function#isStable()}), or null when the property does not
     * hold exactly one stable function. Resolved at most once per instance.
     */
    private transient Function stableFunction;

    /**
     * Whether resolution of {@link #stableFunction} has been attempted.
     */
    private transient boolean stableFunctionResolved;

    /**
     * Cached result of {@link #stableFunction}, meaningful while
     * {@link #stableCacheVersion} matches the current JMeter properties
     * version. Written before {@link #stableCacheVersion}; read after it.
     */
    private volatile transient String stableCacheValue;

    /**
     * The {@link JMeterUtils#getPropertyVersion()} value at which
     * {@link #stableCacheValue} was computed. A change of the JMeter properties
     * (e.g. via {@code __setProperty}) invalidates the cached value.
     */
    private volatile transient long stableCacheVersion = -1L;

    public FunctionProperty(String name, CompoundVariable func) {
        super(name);
        function = func;
    }

    public FunctionProperty() {
        super();
    }

    @Override
    public void setObjectValue(Object v) {
        if (v instanceof CompoundVariable compoundVariable && !isRunningVersion()) {
            function = compoundVariable;
            resetStableCache();
        } else {
            overrideValue = v.toString();
        }
    }

    private void resetStableCache() {
        stableFunction = null;
        stableFunctionResolved = false;
        stableCacheValue = null;
        stableCacheVersion = -1L;
    }

    @Override
    public boolean equals(Object o) {
        if (o instanceof FunctionProperty) {
            if (function != null) {
                return function.equals(((JMeterProperty) o).getObjectValue());
            }
        }
        return false;
    }

    @Override
    public int hashCode(){
        int hash = super.hashCode();
        if (function != null) {
            hash = hash*37 + function.hashCode();
        }
        return hash;
    }

    /**
     * Executes the function (and caches the value for the duration of the test
     * iteration) if the property is a running version. Otherwise, the raw
     * string representation of the function is provided.
     *
     * <p>When the property holds a single stable function (see
     * {@link Function#isStable()}), its result is cached across samples and
     * threads, and invalidated when the JMeter properties change.</p>
     *
     * @see JMeterProperty#getStringValue()
     */
    @Override
    public String getStringValue() {
        if (!isRunningVersion() /*|| !ctx.isSamplingStarted()*/) {
            log.debug("Not running version, return raw function string");
            return function.getRawParameters();
        }
        String overrideValue = this.overrideValue;
        if (overrideValue != null) {
            return overrideValue;
        }
        String stableValue = getStableValue();
        if (stableValue != null) {
            return stableValue;
        }
        JMeterContext ctx = JMeterContextService.getContext();// Expensive, so
                                                                // do
        // once
        if (!FUNCTION_CACHE_PER_ITERATION || !ctx.isSamplingStarted()) {
            return function.execute();
        }
        log.debug("Running version, executing function");
        int iter = ctx.getVariables() != null ? ctx.getVariables().getIteration() : -1;
        if (iter < testIteration) {
            testIteration = -1;
        }
        if (iter > testIteration || cacheValue == null) {
            testIteration = iter;
            cacheValue = function.execute();
        }
        return cacheValue;

    }

    /**
     * Returns the cached result of a stable single function, computing and
     * caching it when the JMeter properties changed since the last evaluation.
     * <p>
     * Stable functions ignore the thread context, so they are evaluated with a
     * null context and the result may be shared between threads. The cache
     * survives sample recovery; it is only invalidated by a change of the
     * JMeter properties (see {@link JMeterUtils#getPropertyVersion()}).
     *
     * @return the cached function result, or null when the property does not
     *         hold a single stable function
     */
    private String getStableValue() {
        if (!stableFunctionResolved) {
            stableFunctionResolved = true;
            CompoundVariable func = function;
            if (func != null) {
                Function single = func.singleFunction();
                if (single != null && single.isStable()) {
                    stableFunction = single;
                }
            }
        }
        Function stableFunc = stableFunction;
        if (stableFunc == null) {
            return null;
        }
        long version = JMeterUtils.getPropertyVersion();
        // Read the version before the value: the writer stores the value
        // before the version, so a matching version guarantees a consistent
        // value read.
        if (version == stableCacheVersion) {
            String cached = stableCacheValue;
            if (cached != null) {
                return cached;
            }
        }
        try {
            String value = stableFunc.execute(null, null);
            stableCacheValue = value;
            stableCacheVersion = version;
            return value;
        } catch (InvalidVariableException e) {
            // Should not happen for a stable function; fall back to the
            // regular evaluation path
            log.debug("Stable function failed: {}", stableFunc.getReferenceKey(), e);
            return null;
        }
    }

    /**
     * @see JMeterProperty#getObjectValue()
     */
    @Override
    public Object getObjectValue() {
        return function;
    }

    /**
     * Returns the unevaluated value that should be persisted in a test plan.
     *
     * <p>A value assigned while the property is running is an edit of the
     * original expression, so it takes precedence over the compiled function.
     * The compiled function itself is transient execution state and must not be
     * serialized.</p>
     *
     * @return the latest override, the raw function expression, or {@code null}
     *         when this property has already lost its compiled function
     */
    public String getRawValue() {
        if (overrideValue != null) {
            return overrideValue;
        }
        return function == null ? null : function.getRawParameters();
    }

    @Override
    public FunctionProperty clone() {
        FunctionProperty prop = (FunctionProperty) super.clone();
        prop.cacheValue = cacheValue;
        prop.overrideValue = overrideValue;
        prop.testIteration = testIteration;
        prop.function = function;
        // The clone shares the same function, so it inherits the stable
        // cache (still keyed by the properties version)
        prop.stableFunction = stableFunction;
        prop.stableFunctionResolved = stableFunctionResolved;
        prop.stableCacheValue = stableCacheValue;
        prop.stableCacheVersion = stableCacheVersion;
        return prop;
    }

    /**
     * @see JMeterProperty#recoverRunningVersion(TestElement)
     */
    @Override
    public void recoverRunningVersion(TestElement owner) {
        cacheValue = null;
        overrideValue = null;
        // Note: the stable function cache is deliberately kept: a stable
        // function result only changes when the JMeter properties change,
        // which is tracked by the properties version, so the cached value
        // survives sample recovery.
    }
}
