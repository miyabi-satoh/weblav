use std::sync::{Mutex, MutexGuard, PoisonError};

/// 鍵を取る。持ったまま panic したスレッドがあっても、中身を引き継いで続ける。
/// 途中で panic しても中身が壊れない (1つの値を差し替えるだけなど) 鍵にだけ使う。
pub(crate) fn locked<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
