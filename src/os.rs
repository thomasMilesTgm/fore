//! A failed call to the operating system, with the name of the call.

use std::ffi::c_int;
use std::io;

#[derive(Debug, thiserror::Error)]
#[error("{call} failed")]
pub struct OsError {
    pub call: &'static str,
    pub source: io::Error,
}

impl OsError {
    /// The value returned by a call that reports failure as -1 and sets `errno`.
    pub(crate) fn check(call: &'static str, returned: c_int) -> Result<c_int, Self> {
        if returned == -1 {
            return Err(Self::last(call));
        }
        Ok(returned)
    }

    /// For a call that returns an error number, with zero for success.
    pub(crate) fn check_errno(call: &'static str, errno: c_int) -> Result<(), Self> {
        if errno != 0 {
            return Err(Self {
                call,
                source: io::Error::from_raw_os_error(errno),
            });
        }
        Ok(())
    }

    /// The calling thread's `errno`, as the failure of `call`.
    pub(crate) fn last(call: &'static str) -> Self {
        Self {
            call,
            source: io::Error::last_os_error(),
        }
    }
}
