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

package org.apache.jmeter.functions;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.Properties;
import java.util.concurrent.CompletableFuture;

import org.apache.jmeter.engine.util.CompoundVariable;
import org.apache.jmeter.junit.JMeterTestCase;
import org.apache.jmeter.testelement.property.FunctionProperty;
import org.apache.jmeter.threads.JMeterContext;
import org.apache.jmeter.threads.JMeterContextService;
import org.apache.jmeter.threads.JMeterVariables;
import org.apache.jmeter.util.JMeterUtils;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;

class PropertyEvaluationTest extends JMeterTestCase {
    private static final String KEY = "test.live.property.lookup";

    @AfterEach
    void removeProperty() {
        JMeterUtils.getJMeterProperties().remove(KEY);
    }

    private static FunctionProperty running(String expression) {
        FunctionProperty property = new FunctionProperty("value", new CompoundVariable(expression));
        property.setRunningVersion(true);
        return property;
    }

    @Test
    void readsLivePropertiesThroughClonesAndRecovery() {
        Properties props = JMeterUtils.getJMeterProperties();
        FunctionProperty value = running("${__P(" + KEY + ",fallback)}");
        FunctionProperty named = running("${__property(" + KEY + ")}");
        FunctionProperty defined = running("${__isPropDefined(" + KEY + ")}");
        assertEquals("fallback", value.getStringValue());
        assertEquals(KEY, named.getStringValue());
        assertEquals("false", defined.getStringValue());
        FunctionProperty clone = value.clone();

        props.setProperty(KEY, " first ");
        assertEquals("first", clone.getStringValue());
        assertEquals("first", named.getStringValue());
        assertEquals("true", defined.getStringValue());
        JMeterUtils.setProperty(KEY, "second");
        assertEquals("second", value.getStringValue());
        value.setObjectValue("override");
        assertEquals("override", value.getStringValue());
        props.remove(KEY);
        value.recoverRunningVersion(null);
        assertEquals("fallback", value.getStringValue());
        assertEquals("fallback", clone.getStringValue());
        assertEquals(KEY, named.getStringValue());
        assertEquals("false", defined.getStringValue());
    }

    @Test
    void sharedExpressionObservesCompletedWritesAcrossThreads() {
        FunctionProperty value = running("${__P(" + KEY + ")}");
        assertEquals("1", value.getStringValue());
        for (int i = 0; i < 50; i++) {
            String expected = Integer.toString(i);
            JMeterUtils.getJMeterProperties().put(KEY, expected);
            CompletableFuture<String> other = CompletableFuture.supplyAsync(value::getStringValue);
            assertEquals(expected, value.getStringValue());
            assertEquals(expected, other.join());
        }
    }

    @Test
    void dynamicArgumentsAndVariableWritesRunEveryTime() {
        JMeterContext context = JMeterContextService.getContext();
        JMeterVariables previous = context.getVariables();
        JMeterVariables vars = new JMeterVariables();
        context.setVariables(vars);
        try {
            FunctionProperty dynamic = running("${__P(${key},${fallback})}");
            FunctionProperty store = running("${__property(" + KEY + ",saved)}");
            vars.put("key", KEY);
            vars.put("fallback", "a");
            assertEquals("a", dynamic.getStringValue());
            vars.put("fallback", "b");
            assertEquals("b", dynamic.getStringValue());
            JMeterUtils.setProperty(KEY, "live");
            assertEquals("live", dynamic.getStringValue());
            vars.put("key", KEY + ".missing");
            assertEquals("b", dynamic.getStringValue());
            for (int i = 0; i < 2; i++) {
                vars.remove("saved");
                assertEquals("live", store.getStringValue());
                assertEquals("live", vars.get("saved"));
            }
        } finally {
            context.setVariables(previous);
        }
    }

    @Test
    void parsedLiteralsAndRecompilationMatchNormalExecution() throws Exception {
        CompoundVariable expression = new CompoundVariable("${__P(" + KEY + ",a\\,b)}");
        assertEquals("a,b", expression.execute());
        CompoundVariable copy = expression.getFunction();
        expression.clear();
        assertEquals("", expression.execute());
        expression.setParameters("prefix-${__P(" + KEY + ",new)}");
        assertEquals("prefix-new", expression.execute());
        assertEquals("a,b", copy.execute());
        JMeterUtils.setProperty(KEY, "changed");
        assertEquals("changed", copy.execute());
        assertEquals("prefix-changed", expression.execute());
    }
}
