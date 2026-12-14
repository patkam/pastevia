use std::future::Future;
use std::pin::{Pin, pin};
use std::time::Duration;

use futures_util::future::{Either, select};

pub trait Runtime: Clone + 'static {
    type Sleep: Future<Output = ()>;

    fn sleep(&self, d: Duration) -> Self::Sleep;

    fn spawn(&self, task: Pin<Box<dyn Future<Output = ()>>>);
}

pub async fn within<R: Runtime, F: Future>(rt: &R, d: Duration, f: F) -> Option<F::Output> {
    match select(pin!(f), pin!(rt.sleep(d))).await {
        Either::Left((v, _)) => Some(v),
        Either::Right(_) => None,
    }
}
