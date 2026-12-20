//! Long tasks: one brain plans once and a local executor runs the work as a job.

mod model;
mod run;
mod runtime;
#[cfg(test)]
mod tests;

pub(crate) use model::TaskSpec;
pub(crate) use runtime::run_job_task;
