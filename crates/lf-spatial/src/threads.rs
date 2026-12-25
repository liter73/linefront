//! Работа по блокам в несколько потоков. Результат не зависит от их числа: каждая задача пишет
//! только своё, а итоги складываются в порядке задач.

#[cfg(feature = "parallel")]
pub(crate) fn for_each<T: Send>(jobs: Vec<T>, work: impl Fn(T) + Sync + Send) {
    use rayon::prelude::*;
    jobs.into_par_iter().for_each(work);
}

#[cfg(not(feature = "parallel"))]
pub(crate) fn for_each<T>(jobs: Vec<T>, work: impl Fn(T)) {
    jobs.into_iter().for_each(work);
}

#[cfg(feature = "parallel")]
pub(crate) fn map<T: Send>(count: usize, work: impl Fn(usize) -> T + Sync + Send) -> Vec<T> {
    use rayon::prelude::*;
    (0..count).into_par_iter().map(work).collect()
}

#[cfg(not(feature = "parallel"))]
pub(crate) fn map<T>(count: usize, work: impl Fn(usize) -> T) -> Vec<T> {
    (0..count).map(work).collect()
}
