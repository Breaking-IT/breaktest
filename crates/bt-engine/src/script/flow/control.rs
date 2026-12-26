//! Flow control from JavaScript: transactions, retries, background work, pauses, samples,
//! stops and the error policy.

use super::*;

/// `__txFinish(t, failed)`: combined fast path for `__txWait(t)` + `__txEnd(t, failed)`.
/// When nothing started in transaction `t` (outside a retry attempt) is pending, ends the
/// transaction immediately in one FFI call and returns `undefined`. Otherwise returns a promise
/// resolved once pending work drains (caller must still call `__txEnd` afterwards).
pub(in crate::script) fn tx_finish_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let tx = args.get(0).int32_value(scope).unwrap_or(-1);
    if tx < 0
        || ops
            .tx_pending
            .borrow()
            .get(tx as usize)
            .is_none_or(|n| *n == 0)
    {
        ops.ops.borrow_mut().push(Op::TxEnd {
            index: tx,
            failed: args.get(1).boolean_value(scope),
        });
        return;
    }
    let Some(resolver) = v8::PromiseResolver::new(scope) else {
        return;
    };
    resolver.get_promise(scope).mark_as_handled();
    rv.set(resolver.get_promise(scope).into());
    ops.tx_waiters
        .borrow_mut()
        .push((tx, v8::Global::new(scope, resolver)));
}

/// `__txWait(t)`: undefined when nothing started in transaction `t` (outside a retry attempt)
/// is pending; otherwise a promise resolved once nothing is.
pub(in crate::script) fn tx_wait_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let tx = args.get(0).int32_value(scope).unwrap_or(-1);
    if tx < 0
        || ops
            .tx_pending
            .borrow()
            .get(tx as usize)
            .is_none_or(|n| *n == 0)
    {
        return;
    }
    let Some(resolver) = v8::PromiseResolver::new(scope) else {
        return;
    };
    resolver.get_promise(scope).mark_as_handled();
    rv.set(resolver.get_promise(scope).into());
    ops.tx_waiters
        .borrow_mut()
        .push((tx, v8::Global::new(scope, resolver)));
}
/// Scoped drains need the outstanding promises, but completion is already known natively.
/// Remove them before settling, without allocating a JS .then and two cleanup closures.
pub(in crate::script) fn track_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let Ok(promise) = v8::Local::<v8::Promise>::try_from(args.get(0)) else {
        return;
    };
    let Ok(owners) = v8::Local::<v8::Array>::try_from(args.get(1)) else {
        return;
    };
    let mut tracked = Vec::with_capacity(owners.length() as usize);
    for i in 0..owners.length() {
        let Some(owner) = owners
            .get_index(scope, i)
            .and_then(|v| v8::Local::<v8::Set>::try_from(v).ok())
        else {
            continue;
        };
        owner.add(scope, promise.into());
        tracked.push(v8::Global::new(scope, owner));
    }
    let attempt = v8::Local::<v8::Object>::try_from(args.get(2))
        .ok()
        .map(|v| v8::Global::new(scope, v));
    ops.tracked
        .borrow_mut()
        .entry(promise.get_identity_hash().get())
        .or_default()
        .push(TrackedOperation {
            promise: v8::Global::new(scope, promise),
            owners: tracked,
            attempt,
        });
    rv.set(promise.into());
}

pub(super) fn settle_tracking(
    scope: &mut v8::PinScope,
    ops: &FlowOps,
    promise: v8::Local<v8::Promise>,
    value: &Settle,
) {
    let mut tracked = ops.tracked.borrow_mut();
    // Only operations of retry attempts are tracked here.
    if tracked.is_empty() {
        return;
    }
    let key = promise.get_identity_hash().get();
    let Some(bucket) = tracked.get_mut(&key) else {
        return;
    };
    // Identity hashes can collide. Compare the actual promise before removing an owner.
    let Some(index) = bucket
        .iter()
        .position(|entry| v8::Local::new(scope, &entry.promise).strict_equals(promise.into()))
    else {
        return;
    };
    let entry = bucket.swap_remove(index);
    if bucket.is_empty() {
        tracked.remove(&key);
    }
    drop(tracked);
    for owner in entry.owners {
        v8::Local::new(scope, &owner).delete(scope, promise.into());
    }
    if matches!(value, Settle::Reject(message) if message.contains("AttemptFailed"))
        && let Some(attempt) = entry.attempt
    {
        let attempt = v8::Local::new(scope, &attempt);
        let key = v8::String::new(scope, "failed").unwrap();
        let value = v8::Boolean::new(scope, true);
        attempt.set(scope, key.into(), value.into());
    }
}

pub(in crate::script) fn drain_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    if args.get(0).boolean_value(scope) {
        if ops.drain_depth.get() == 0 {
            ops.drain_deadline
                .set(Some(Instant::now() + Duration::from_secs(5)));
        }
        ops.drain_depth.set(ops.drain_depth.get() + 1);
    } else {
        ops.drain_depth.set(ops.drain_depth.get().saturating_sub(1));
        if ops.drain_depth.get() == 0 {
            ops.drain_deadline.set(None);
        }
    }
}

fn decode_sleep(source: &str, plain_string: bool) -> Result<crate::program::Delay, String> {
    use crate::program::Delay;
    use bt_plan::model::ShapedDelay;
    let shape = if plain_string {
        ShapedDelay::Fixed(bt_plan::duration::Dur(bt_plan::duration::parse(source)?))
    } else {
        let value: serde_json::Value =
            serde_json::from_str(source).map_err(|e| format!("invalid sleep delay: {e}"))?;
        match value.as_str() {
            Some(text) => {
                ShapedDelay::Fixed(bt_plan::duration::Dur(bt_plan::duration::parse(text)?))
            }
            None => serde_json::from_value::<ShapedDelay>(value)
                .map_err(|e| format!("invalid sleep delay: {e}"))?,
        }
    };
    let delay = match shape {
        ShapedDelay::Fixed(duration) => Delay::Fixed(duration.0),
        ShapedDelay::Random(range) | ShapedDelay::Gaussian(range) if range.min > range.max => {
            return Err("sleep minimum must not exceed maximum".into());
        }
        ShapedDelay::Random(range) => Delay::Random(range.min.0, range.max.0),
        ShapedDelay::Gaussian(range) => Delay::Gaussian(range.min.0, range.max.0),
    };
    let maximum = match delay {
        Delay::Fixed(duration) => duration,
        Delay::Random(_, maximum) | Delay::Gaussian(_, maximum) => maximum,
    };
    // Tokio timers track deadlines in milliseconds. Windows Instant can represent
    // durations larger than that timer range.
    if u64::try_from(maximum.as_millis()).is_err() || Instant::now().checked_add(maximum).is_none()
    {
        return Err("sleep duration exceeds the platform deadline range".into());
    }
    Ok(delay)
}
pub(in crate::script) fn custom_metric_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "sample requires an active flow");
    };
    let name = host::arg(scope, &args, 0);
    if name.trim().is_empty() {
        return host::throw(scope, "sample requires a nonempty name");
    }
    let number = |i| {
        v8::Local::<v8::Number>::try_from(args.get(i))
            .ok()
            .map(|n| n.value())
    };
    let Some(ms) = number(1).filter(|ms| (0.0..=i32::MAX as f64).contains(ms)) else {
        return host::throw(
            scope,
            "sample response time must be a nonnegative number within the database millisecond range",
        );
    };
    let end = if args.get(2).is_undefined() {
        std::time::SystemTime::now()
    } else {
        let Some(ms) = number(2)
            .filter(|ms| ms.fract() == 0.0 && (0.0..=8_640_000_000_000_000.0).contains(ms))
        else {
            return host::throw(
                scope,
                "sample timestamp must be a valid nonnegative Unix timestamp in milliseconds",
            );
        };
        let Some(time) = std::time::UNIX_EPOCH.checked_add(Duration::from_millis(ms as u64)) else {
            return host::throw(scope, "sample timestamp exceeds the platform range");
        };
        time
    };
    let fields = if let Some(status) = number(5) {
        if status.fract() != 0.0 || !(100.0..=599.0).contains(&status) {
            return host::throw(scope, "sample status must be between 100 and 599");
        }
        CustomMetricFields {
            status: Some(status as u16),
            ..Default::default()
        }
    } else if let Some(json) = host::optional_arg(scope, &args, 5) {
        match serde_json::from_str::<CustomMetricFields>(&json) {
            Ok(fields) => fields,
            Err(e) => return host::throw(scope, &format!("Invalid sample options: {e}")),
        }
    } else {
        CustomMetricFields::default()
    };
    if fields.status.is_some_and(|s| !(100..=599).contains(&s)) {
        return host::throw(scope, "sample status must be between 100 and 599");
    }
    if [Some(fields.latency_ms), fields.connect_ms]
        .into_iter()
        .flatten()
        .any(|ms| !(0.0..=i32::MAX as f64).contains(&ms))
    {
        return host::throw(
            scope,
            "sample timings must be nonnegative milliseconds within the database range",
        );
    }
    if fields.sent_bytes > i32::MAX as u32 || fields.received_bytes > i32::MAX as u32 {
        return host::throw(scope, "sample byte counts exceed the database range");
    }
    ops.ops.borrow_mut().push(Op::CustomMetric {
        successful: args.get(6).boolean_value(scope),
        fields,
        name,
        elapsed: Duration::from_secs_f64(ms / 1000.0),
        end,
        tx: index_arg(&args, 3),
        retry: index_arg(&args, 4),
    });
}

pub(in crate::script) fn sleep_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "sleep requires an active flow");
    };
    // A flow pauses with the same few delays over and over: each is decoded once per worker.
    thread_local! { static DELAYS: RefCell<HashMap<(bool, String), crate::program::Delay>> = RefCell::default(); }
    let source = host::arg(scope, &args, 0);
    let plain_string = args.get(3).is_true();
    let key = (plain_string, source);
    let delay = match DELAYS.with(|kept| kept.borrow().get(&key).copied()) {
        Some(delay) => delay,
        None => match decode_sleep(&key.1, plain_string) {
            Ok(delay) => {
                DELAYS.with(|kept| {
                    let mut kept = kept.borrow_mut();
                    if kept.len() < 1024 {
                        kept.insert(key, delay);
                    }
                });
                delay
            }
            Err(error) => {
                // Not left to the flow: a `catch` or a `vu.retry` around it would hide it.
                let (_, source) = key;
                let shown = if plain_string {
                    serde_json::to_string(&source).unwrap_or(source)
                } else {
                    source
                };
                let message = format!("vu.sleep({shown}): {error}");
                ops.invalid
                    .borrow_mut()
                    .get_or_insert_with(|| message.clone());
                host::host(scope).stop.set(Some(Stop::Test));
                return host::throw(scope, &message);
            }
        },
    };
    let tx = index_arg(&args, 1);
    let retry = index_arg(&args, 2);
    let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::Sleep {
        terminal: args.get(4).is_true(),
        resolver,
        delay,
        tx,
    });
}
pub(in crate::script) fn tx_begin_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else {
        return host::throw(scope, "transaction requires an active flow");
    };
    let name = host::arg(scope, &args, 0);
    let parent = args.get(1).int32_value(scope).unwrap_or(-1);
    let index = ops.next_tx.get();
    ops.next_tx.set(index + 1);
    {
        // A parent is always an earlier transaction, so the chain of parents ends.
        let mut parents = ops.tx_parent.borrow_mut();
        parents.resize(index as usize, -1);
        parents.push(if parent < index { parent } else { -1 });
        ops.tx_pending.borrow_mut().resize(index as usize + 1, 0);
    }
    ops.ops.borrow_mut().push(Op::TxBegin {
        tags: host::optional_arg(scope, &args, 4),
        timing: host::arg(scope, &args, 3),
        index,
        name,
        parent,
        retry: args.get(2).int32_value(scope).unwrap_or(-1),
    });
    rv.set(v8::Integer::new(scope, index).into());
}
pub(in crate::script) fn tx_end_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        ops.ops.borrow_mut().push(Op::TxEnd {
            index: args.get(0).int32_value(scope).unwrap_or(-1),
            failed: args.get(1).boolean_value(scope),
        });
    }
}
pub(in crate::script) fn background_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let options = match serde_json::from_str(&host::arg(scope, &args, 0)) {
        Ok(v) => v,
        Err(e) => return host::throw(scope, &e.to_string()),
    };
    let callback = match v8::Local::<v8::Function>::try_from(args.get(1)) {
        Ok(f) => v8::Global::new(scope, f),
        Err(_) => return host::throw(scope, "background requires a callback"),
    };
    let tx = index_arg(&args, 2);
    let retry = index_arg(&args, 3);
    let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::Background {
        resolver,
        options,
        callback,
    });
}
pub(in crate::script) fn background_control_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let key = host::arg(scope, &args, 0);
    let action = host::arg(scope, &args, 1);
    let tx = index_arg(&args, 2);
    let retry = index_arg(&args, 3);
    let Some(resolver) = promise(scope, &mut rv, ops, tx, retry) else {
        return;
    };
    ops.ops.borrow_mut().push(Op::BackgroundControl {
        resolver,
        key,
        action,
    });
}
pub(in crate::script) fn retry_begin_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    mut rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let index = ops.next_retry.get();
    ops.next_retry.set(index + 1);
    ops.ops.borrow_mut().push(Op::RetryBegin {
        index,
        number: args.get(0).uint32_value(scope).unwrap_or(1),
        hold: args.get(1).boolean_value(scope),
        parent: args.get(2).int32_value(scope).unwrap_or(-1),
        tx: args.get(3).int32_value(scope).unwrap_or(-1),
    });
    rv.set(v8::Integer::new(scope, index).into());
}
pub(in crate::script) fn retry_end_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    if let Some(ops) = ops(scope) {
        ops.ops.borrow_mut().push(Op::RetryEnd {
            index: args.get(0).int32_value(scope).unwrap_or(-1),
            keep: args.get(1).boolean_value(scope),
            restore: args.get(2).boolean_value(scope),
        });
    }
}
pub(in crate::script) fn stop_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let level = host::arg(scope, &args, 0);
    let stop = match level.as_str() {
        "iteration" => Stop::Iteration,
        "user" => Stop::User,
        "test" => Stop::Test,
        _ => return host::throw(scope, "invalid stop scope"),
    };
    host::host(scope).stop.set(Some(stop));
}
pub(in crate::script) fn policy_callback(
    scope: &mut v8::PinScope,
    args: v8::FunctionCallbackArguments,
    _rv: v8::ReturnValue,
) {
    let Some(ops) = ops(scope) else { return };
    let value = host::arg(scope, &args, 0);
    use crate::program::OnError;
    ops.policy.set(match value.as_str() {
        "continue" => Some(OnError::Continue),
        "stop" => Some(OnError::NextIteration),
        "stopUser" => Some(OnError::StopUser),
        "stopTest" => Some(OnError::StopTest),
        _ => None,
    });
}

#[cfg(test)]
mod sleep_tests {
    use super::*;
    #[test]
    fn shaped_sleep_uses_the_native_seeded_distributions() {
        for (source, native) in [
            (
                r#"{"random":{"min":"1ms","max":"30ms"}}"#,
                crate::program::Delay::Random(Duration::from_millis(1), Duration::from_millis(30)),
            ),
            (
                r#"{"gaussian":{"min":"1ms","max":"30ms"}}"#,
                crate::program::Delay::Gaussian(
                    Duration::from_millis(1),
                    Duration::from_millis(30),
                ),
            ),
        ] {
            let decoded = decode_sleep(source, false).unwrap();
            let mut actual = fastrand::Rng::with_seed(8675309);
            let mut expected = fastrand::Rng::with_seed(8675309);
            for _ in 0..256 {
                assert_eq!(decoded.pick(&mut actual), native.pick(&mut expected));
            }
        }
    }
    #[test]
    fn compound_sleep_strings_use_native_duration_parsing() {
        let delay = decode_sleep(r#""1m30s""#, false).unwrap();
        assert_eq!(
            delay.pick(&mut fastrand::Rng::with_seed(1)),
            Duration::from_secs(90)
        );
        let plain = decode_sleep("1m30s", true).unwrap();
        assert_eq!(
            plain.pick(&mut fastrand::Rng::with_seed(1)),
            Duration::from_secs(90)
        );
    }
    #[test]
    fn malformed_sleep_ranges_fail_before_queueing() {
        for source in [
            r#"{"random":{"min":"2s","max":"1s"}}"#,
            r#"{"gaussian":{"min":"2s","max":"1s"}}"#,
            r#"{"random":{"min":"1s","max":"2s","extra":1}}"#,
            r#""10000000000000000000s""#,
            "123",
        ] {
            assert!(decode_sleep(source, false).is_err(), "accepted {source}");
        }
    }
}
