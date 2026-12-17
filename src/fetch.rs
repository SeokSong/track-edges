//! Polite downloading: retries with growing waits, at most `workers` requests at a time.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};
use std::thread;
use std::time::Duration;

use crate::{HttpError, Options};

/// Longest single wait between tries.
const MAX_WAIT: Duration = Duration::from_secs(60);

/// Call `f` until it works, at most `opts.tries` times. NotFound is final; RateLimited waits what the
/// server asked (or the backoff), anything else waits the backoff, which doubles each try.
pub fn with_retry<T>(
    opts: &Options,
    mut f: impl FnMut() -> Result<T, HttpError>,
) -> Result<T, HttpError> {
    let mut wait = opts.backoff;
    let mut last = HttpError::Other("no try made".into());
    for attempt in 0..opts.tries.max(1) {
        match f() {
            Ok(v) => return Ok(v),
            Err(HttpError::NotFound) => return Err(HttpError::NotFound),
            Err(e) => {
                let asked = match &e {
                    HttpError::RateLimited {
                        retry_after: Some(s),
                    } => Some(Duration::from_secs(*s)),
                    _ => None,
                };
                last = e;
                if attempt + 1 < opts.tries {
                    thread::sleep(asked.unwrap_or(wait).min(MAX_WAIT));
                    wait = (wait * 2).min(MAX_WAIT);
                }
            }
        }
    }
    Err(last)
}

/// Run `f` on every item with `workers` threads; `done(n)` is called on the calling thread after each
/// item (so it need not be Sync). Stops at the first error and returns it.
pub fn parallel<T: Sync, R: Send, E: Send>(
    items: &[T],
    workers: usize,
    f: impl Fn(&T) -> Result<R, E> + Sync,
    mut done: impl FnMut(usize),
) -> Result<Vec<R>, E> {
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let out: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    let first_err: Mutex<Option<E>> = Mutex::new(None);
    let (tx, rx) = mpsc::channel::<()>();
    thread::scope(|s| {
        for _ in 0..workers.max(1).min(items.len().max(1)) {
            let tx = tx.clone();
            let (next, stop, out, first_err, f) = (&next, &stop, &out, &first_err, &f);
            s.spawn(move || {
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= items.len() {
                        break;
                    }
                    match f(&items[i]) {
                        Ok(r) => out.lock().unwrap_or_else(|p| p.into_inner())[i] = Some(r),
                        Err(e) => {
                            stop.store(true, Ordering::Relaxed);
                            first_err
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .get_or_insert(e);
                        }
                    }
                    let _ = tx.send(());
                }
            });
        }
        drop(tx);
        let mut n = 0;
        for () in rx {
            n += 1;
            done(n);
        }
    });
    if let Some(e) = first_err.into_inner().unwrap_or_else(|p| p.into_inner()) {
        return Err(e);
    }
    Ok(out
        .into_inner()
        .unwrap_or_else(|p| p.into_inner())
        .into_iter()
        .map(|r| r.expect("every item ran"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    fn quick() -> Options {
        Options {
            workers: 4,
            backoff: Duration::from_millis(1),
            tries: 3,
        }
    }

    #[test]
    fn retries_then_succeeds() {
        let calls = Cell::new(0);
        let r = with_retry(&quick(), || {
            calls.set(calls.get() + 1);
            if calls.get() < 3 {
                Err(HttpError::RateLimited { retry_after: None })
            } else {
                Ok(7)
            }
        });
        assert_eq!(r, Ok(7));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn not_found_is_not_retried() {
        let calls = Cell::new(0);
        let r: Result<(), _> = with_retry(&quick(), || {
            calls.set(calls.get() + 1);
            Err(HttpError::NotFound)
        });
        assert_eq!(r, Err(HttpError::NotFound));
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn gives_up_after_the_tries() {
        let calls = Cell::new(0);
        let r: Result<(), _> = with_retry(&quick(), || {
            calls.set(calls.get() + 1);
            Err(HttpError::Other("down".into()))
        });
        assert_eq!(r, Err(HttpError::Other("down".into())));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn parallel_keeps_order_and_counts() {
        let items: Vec<u32> = (0..50).collect();
        let running = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let mut seen = 0;
        let r: Result<Vec<u32>, ()> = parallel(
            &items,
            4,
            |&i| {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                thread::sleep(Duration::from_millis(1));
                running.fetch_sub(1, Ordering::SeqCst);
                Ok(i * 2)
            },
            |n| seen = n,
        );
        assert_eq!(r.unwrap(), items.iter().map(|i| i * 2).collect::<Vec<_>>());
        assert_eq!(seen, 50);
        assert!(most.load(Ordering::SeqCst) <= 4);
    }

    #[test]
    fn parallel_stops_at_an_error() {
        let items: Vec<u32> = (0..1000).collect();
        let r: Result<Vec<u32>, String> = parallel(
            &items,
            4,
            |&i| {
                if i == 3 {
                    Err("bad".to_string())
                } else {
                    Ok(i)
                }
            },
            |_| {},
        );
        assert_eq!(r.unwrap_err(), "bad");
    }
}
