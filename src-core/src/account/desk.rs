use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::transport::approval::{Approver, Newcomer};
use crate::transport::pairing::Code;

pub const RUNNING: &str = "approval already running";
pub const NOTHING: &str = "nothing to answer";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "step", rename_all = "camelCase")]
pub enum Step {
    #[default]
    Idle,
    Waiting,
    Showing {
        code: String,
    },
    Asking {
        code: String,
        peer: String,
    },
    Joined {
        peer: String,
    },
    Dialing {
        peer: String,
    },
    Typing {
        peer: String,
    },
    Checking {
        code: String,
        peer: String,
    },
    Approved {
        peer: String,
    },
    Failed {
        reason: String,
    },
}

impl Step {
    fn over(&self) -> bool {
        matches!(
            self,
            Self::Idle | Self::Joined { .. } | Self::Approved { .. } | Self::Failed { .. }
        )
    }
}

pub enum Answer {
    Code(String),
    Accept(bool),
}

#[derive(Default)]
struct Inner {
    step: Step,
    answer: Option<oneshot::Sender<Answer>>,
    task: Option<JoinHandle<()>>,
    turn: u64,
}

#[derive(Clone, Default)]
pub struct Desk(Arc<Mutex<Inner>>);

pub struct Seat {
    desk: Desk,
    turn: u64,
}

impl Desk {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn step(&self) -> Step {
        self.lock().step.clone()
    }

    pub fn run<F>(&self, first: Step, work: impl FnOnce(Seat) -> F) -> Result<(), String>
    where
        F: Future<Output = Result<Step, String>> + Send + 'static,
    {
        let mut inner = self.lock();
        if !inner.step.over() {
            return Err(RUNNING.to_owned());
        }
        inner.step = first;
        inner.turn += 1;
        let turn = inner.turn;
        let work = work(Seat {
            desk: self.clone(),
            turn,
        });
        let desk = self.clone();
        inner.task = Some(tokio::spawn(async move {
            let end = match work.await {
                Ok(step) => step,
                Err(reason) => Step::Failed { reason },
            };
            desk.set(turn, end);
        }));
        Ok(())
    }

    fn set(&self, turn: u64, step: Step) {
        let mut inner = self.lock();
        if inner.turn == turn {
            inner.step = step;
            inner.answer = None;
        }
    }

    pub fn answer(&self, answer: Answer) -> Result<(), String> {
        let mut inner = self.lock();
        let fits = match answer {
            Answer::Code(_) => matches!(inner.step, Step::Typing { .. }),
            Answer::Accept(_) => matches!(inner.step, Step::Asking { .. }),
        };
        let tx = fits.then(|| inner.answer.take()).flatten();
        let _ = tx.ok_or(NOTHING)?.send(answer);
        Ok(())
    }

    pub fn cancel(&self) {
        let mut inner = self.lock();
        if let Some(task) = inner.task.take() {
            task.abort();
        }
        inner.turn += 1;
        inner.step = Step::Idle;
        inner.answer = None;
    }
}

impl Seat {
    async fn ask(&self, step: Step) -> Option<Answer> {
        let (tx, rx) = oneshot::channel();
        {
            let mut inner = self.desk.lock();
            if inner.turn != self.turn {
                return None;
            }
            inner.step = step;
            inner.answer = Some(tx);
        }
        rx.await.ok()
    }
}

impl Approver for Seat {
    async fn typed(&mut self, peer: &str) -> Option<String> {
        let peer = peer.to_owned();
        match self.ask(Step::Typing { peer }).await {
            Some(Answer::Code(code)) => Some(code),
            _ => None,
        }
    }

    fn matched(&mut self, code: Code, peer: &str) {
        let step = Step::Checking {
            code: code.to_string(),
            peer: peer.to_owned(),
        };
        self.desk.set(self.turn, step);
    }
}

impl Newcomer for Seat {
    fn show(&mut self, code: Code) {
        let step = Step::Showing {
            code: code.to_string(),
        };
        self.desk.set(self.turn, step);
    }

    async fn accept(&mut self, code: Code, peer: &str) -> bool {
        let step = Step::Asking {
            code: code.to_string(),
            peer: peer.to_owned(),
        };
        matches!(self.ask(step).await, Some(Answer::Accept(true)))
    }
}
