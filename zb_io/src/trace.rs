//! Chrome Tracing format support for performance analysis.
//!
//! This module provides tracing utilities that output Chrome Tracing JSON format,
//! viewable at chrome://tracing or ui.perfetto.dev.
//!
//! # Usage
//! ```ignore
//! use zb_io::trace::{init_tracer, trace_fn};
//!
//! // Initialize at program start
//! init_tracer(Some("/tmp/trace.json".into()));
//!
//! fn my_function() {
//!     trace_fn!("my_function");
//!     // ... function body
//! } // trace automatically ends when guard drops
//! ```

use serde::Serialize;
use std::cell::RefCell;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

/// Global tracer state
static TRACER_ENABLED: AtomicBool = AtomicBool::new(false);
static TRACER: Mutex<Option<GlobalTracer>> = Mutex::new(None);

// Thread-local for getting thread ID efficiently
thread_local! {
    static THREAD_ID: RefCell<u64> = RefCell::new(0);
}

fn get_thread_id() -> u64 {
    THREAD_ID.with(|id| {
        let mut id = id.borrow_mut();
        if *id == 0 {
            // Parse thread ID from debug format "ThreadId(N)"
            let tid = std::thread::current().id();
            let tid_str = format!("{:?}", tid);
            *id = tid_str
                .trim_start_matches("ThreadId(")
                .trim_end_matches(')')
                .parse()
                .unwrap_or(1);
        }
        *id
    })
}

/// A trace event in Chrome Tracing format.
#[derive(Debug, Clone, Serialize)]
pub struct TraceEvent {
    /// Event name
    pub name: String,
    /// Event category
    pub cat: String,
    /// Phase type: "B" (begin), "E" (end), "X" (complete), "i" (instant)
    pub ph: String,
    /// Timestamp in microseconds
    pub ts: u64,
    /// Process ID
    pub pid: u32,
    /// Thread ID
    pub tid: u64,
    /// Duration in microseconds (only for "X" phase)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dur: Option<u64>,
    /// Additional arguments
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<serde_json::Value>,
}

/// Chrome Tracing output format.
#[derive(Debug, Serialize)]
struct TraceOutput {
    #[serde(rename = "traceEvents")]
    trace_events: Vec<TraceEvent>,
    #[serde(rename = "displayTimeUnit")]
    display_time_unit: String,
}

struct GlobalTracer {
    events: Vec<TraceEvent>,
    start_time: Instant,
    output_path: PathBuf,
    pid: u32,
}

impl GlobalTracer {
    fn new(output_path: PathBuf) -> Self {
        Self {
            events: Vec::new(),
            start_time: Instant::now(),
            output_path,
            pid: std::process::id(),
        }
    }

    fn timestamp(&self) -> u64 {
        self.start_time.elapsed().as_micros() as u64
    }

    fn add_event(&mut self, name: String, cat: String, ph: String, args: Option<serde_json::Value>) {
        self.events.push(TraceEvent {
            name,
            cat,
            ph,
            ts: self.timestamp(),
            pid: self.pid,
            tid: get_thread_id(),
            dur: None,
            args,
        });
    }

    fn write_to_file(&self) -> std::io::Result<()> {
        let output = TraceOutput {
            trace_events: self.events.clone(),
            display_time_unit: "ms".to_string(),
        };

        let mut file = File::create(&self.output_path)?;
        let json = serde_json::to_string_pretty(&output)?;
        file.write_all(json.as_bytes())?;
        Ok(())
    }
}

/// Initialize the global tracer with an optional output path.
/// If `output_path` is `None`, tracing is disabled.
pub fn init_tracer(output_path: Option<PathBuf>) {
    if let Some(path) = output_path {
        let mut tracer = TRACER.lock().unwrap();
        *tracer = Some(GlobalTracer::new(path));
        TRACER_ENABLED.store(true, Ordering::Release);
    }
}

/// Check if tracing is enabled.
#[inline]
pub fn is_tracing_enabled() -> bool {
    TRACER_ENABLED.load(Ordering::Acquire)
}

/// Record a begin event.
pub fn trace_begin(name: &str, cat: &str) {
    if !is_tracing_enabled() {
        return;
    }
    if let Ok(mut tracer) = TRACER.lock() {
        if let Some(ref mut t) = *tracer {
            t.add_event(name.to_string(), cat.to_string(), "B".to_string(), None);
        }
    }
}

/// Record a begin event with arguments.
pub fn trace_begin_with_args(name: &str, cat: &str, args: serde_json::Value) {
    if !is_tracing_enabled() {
        return;
    }
    if let Ok(mut tracer) = TRACER.lock() {
        if let Some(ref mut t) = *tracer {
            t.add_event(name.to_string(), cat.to_string(), "B".to_string(), Some(args));
        }
    }
}

/// Record an end event.
pub fn trace_end(name: &str, cat: &str) {
    if !is_tracing_enabled() {
        return;
    }
    if let Ok(mut tracer) = TRACER.lock() {
        if let Some(ref mut t) = *tracer {
            t.add_event(name.to_string(), cat.to_string(), "E".to_string(), None);
        }
    }
}

/// Record an instant event.
pub fn trace_instant(name: &str, cat: &str) {
    if !is_tracing_enabled() {
        return;
    }
    if let Ok(mut tracer) = TRACER.lock() {
        if let Some(ref mut t) = *tracer {
            t.add_event(name.to_string(), cat.to_string(), "i".to_string(), None);
        }
    }
}

/// Record an instant event with arguments.
pub fn trace_instant_with_args(name: &str, cat: &str, args: serde_json::Value) {
    if !is_tracing_enabled() {
        return;
    }
    if let Ok(mut tracer) = TRACER.lock() {
        if let Some(ref mut t) = *tracer {
            t.add_event(name.to_string(), cat.to_string(), "i".to_string(), Some(args));
        }
    }
}

/// Write the trace file and cleanup.
/// Returns the path if tracing was enabled and file was written successfully.
pub fn finish_tracer() -> Option<PathBuf> {
    if !is_tracing_enabled() {
        return None;
    }

    let mut tracer = TRACER.lock().ok()?;
    let t = tracer.take()?;
    TRACER_ENABLED.store(false, Ordering::Release);

    match t.write_to_file() {
        Ok(()) => Some(t.output_path),
        Err(e) => {
            eprintln!("Failed to write trace file: {}", e);
            None
        }
    }
}

/// RAII guard for automatic trace span management.
/// Created by the `trace_fn!` macro.
pub struct TraceGuard {
    name: &'static str,
    cat: &'static str,
}

impl TraceGuard {
    #[inline]
    pub fn new(name: &'static str, cat: &'static str) -> Self {
        trace_begin(name, cat);
        Self { name, cat }
    }

    #[inline]
    pub fn with_args(name: &'static str, cat: &'static str, args: serde_json::Value) -> Self {
        trace_begin_with_args(name, cat, args);
        Self { name, cat }
    }
}

impl Drop for TraceGuard {
    #[inline]
    fn drop(&mut self) {
        trace_end(self.name, self.cat);
    }
}

/// Create a trace span for a function. The span automatically ends when the guard is dropped.
///
/// # Examples
/// ```ignore
/// fn my_function() {
///     trace_fn!("my_function");
///     // ... function body
/// }
///
/// fn my_function_with_category() {
///     trace_fn!("my_function", "category");
///     // ... function body
/// }
/// ```
#[macro_export]
macro_rules! trace_fn {
    ($name:expr) => {
        let _trace_guard = if $crate::trace::is_tracing_enabled() {
            Some($crate::trace::TraceGuard::new($name, "default"))
        } else {
            None
        };
    };
    ($name:expr, $cat:expr) => {
        let _trace_guard = if $crate::trace::is_tracing_enabled() {
            Some($crate::trace::TraceGuard::new($name, $cat))
        } else {
            None
        };
    };
    ($name:expr, $cat:expr, $args:expr) => {
        let _trace_guard = if $crate::trace::is_tracing_enabled() {
            Some($crate::trace::TraceGuard::with_args($name, $cat, $args))
        } else {
            None
        };
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;
    use tempfile::TempDir;

    // Serialize tests since they share global state
    static TEST_LOCK: StdMutex<()> = StdMutex::new(());

    fn reset_tracer() {
        TRACER_ENABLED.store(false, Ordering::Release);
        *TRACER.lock().unwrap() = None;
    }

    #[test]
    fn tracer_disabled_by_default() {
        let _lock = TEST_LOCK.lock().unwrap();
        reset_tracer();
        assert!(!is_tracing_enabled());
    }

    #[test]
    fn tracer_enabled_after_init() {
        let _lock = TEST_LOCK.lock().unwrap();
        reset_tracer();
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("trace.json");

        init_tracer(Some(path));
        assert!(is_tracing_enabled());

        reset_tracer();
    }

    #[test]
    fn trace_guard_records_events() {
        let _lock = TEST_LOCK.lock().unwrap();
        reset_tracer();
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("trace.json");

        init_tracer(Some(path.clone()));

        {
            let _guard = TraceGuard::new("test_function", "test");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let result_path = finish_tracer();
        assert!(result_path.is_some());

        let content = std::fs::read_to_string(&path).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&content).unwrap();

        let events = parsed.get("traceEvents").unwrap().as_array().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].get("ph").unwrap(), "B");
        assert_eq!(events[1].get("ph").unwrap(), "E");
        assert_eq!(events[0].get("name").unwrap(), "test_function");
    }

    #[test]
    fn trace_fn_macro_works() {
        let _lock = TEST_LOCK.lock().unwrap();
        reset_tracer();
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("trace.json");

        init_tracer(Some(path.clone()));

        fn traced_function() {
            trace_fn!("traced_function");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        traced_function();

        let result_path = finish_tracer();
        assert!(result_path.is_some());

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.contains("traced_function"));
    }

    #[test]
    fn no_overhead_when_disabled() {
        let _lock = TEST_LOCK.lock().unwrap();
        reset_tracer();
        // Should not panic or do anything when tracing is disabled
        trace_fn!("should_not_trace");
        trace_begin("test", "cat");
        trace_end("test", "cat");
    }
}
