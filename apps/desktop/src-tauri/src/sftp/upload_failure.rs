//! Why an upload failed, and whether it may have changed the remote file.

use russh_sftp::client::error::Error as SftpClientError;

use crate::error::AppError;

/// `pub` for the `tests/` crate, which overwrites files directly.
#[derive(Debug)]
pub enum UploadFailure {
    /// Nothing was written: the upload never started, or the server refused to
    /// open the file.
    Untouched(AppError),
    /// The file was opened, or the reply to opening it was lost.
    MaybeWritten(AppError),
}

impl UploadFailure {
    /// `error` is what `create` returned. Only a status reply proves that the
    /// server did not open the file.
    pub(super) fn from_create(context: &str, error: SftpClientError) -> Self {
        let refused = matches!(error, SftpClientError::Status(_));
        let error = super::sftp_err(context, error);
        if refused {
            Self::Untouched(error)
        } else {
            Self::MaybeWritten(error)
        }
    }
}

impl From<UploadFailure> for AppError {
    fn from(failure: UploadFailure) -> Self {
        match failure {
            UploadFailure::Untouched(error) | UploadFailure::MaybeWritten(error) => error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_reply_to_create_may_have_truncated_the_file() {
        let failure = UploadFailure::from_create("upload", SftpClientError::Timeout);

        assert!(matches!(failure, UploadFailure::MaybeWritten(_)));
    }
}
