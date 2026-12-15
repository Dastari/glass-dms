//! RFC 3030 section 2. BDAT framing is independent of SMTP line framing.
use super::*;

#[derive(Default)]
pub(super) enum Chunks {
    #[default]
    Ready,
    Receiving(Vec<u8>),
    Failed,
}

pub(super) enum Frame {
    Reply(&'static str),
    Complete(Vec<u8>),
    Close,
}

impl Chunks {
    pub(super) fn receive(
        &mut self,
        io: &mut impl Read,
        text: &[u8],
        allowed: bool,
    ) -> Result<Frame> {
        // smtp-proto accepts additional arguments after LAST. Parse the exact
        // grammar here because this count controls the next command boundary.
        let mut fields = text.split(|b| *b == b' ').skip(1);
        let Some(size) = fields
            .next()
            .filter(|s| s.iter().all(u8::is_ascii_digit))
            .and_then(|s| std::str::from_utf8(s).ok()?.parse::<u64>().ok())
        else {
            // No trustworthy frame boundary. Never interpret body bytes as commands.
            return Ok(Frame::Close);
        };
        let end = fields.next();
        let last = end.is_some_and(|s| s.eq_ignore_ascii_case(b"LAST"));
        let body = match std::mem::replace(self, Self::Failed) {
            Self::Receiving(body) => Some(body),
            Self::Ready => Some(Vec::new()),
            Self::Failed => None,
        };
        let reject = if text.len() > 510 || (end.is_some() && !last) || fields.next().is_some() {
            Some("501 5.5.4 Invalid BDAT arguments")
        } else if !allowed || body.is_none() {
            Some("503 5.5.1 Bad sequence, RSET required")
        } else if body
            .as_ref()
            .is_some_and(|bytes| size > (LIMIT - bytes.len()) as u64)
        {
            Some("552 5.3.4 Message too large")
        } else {
            None
        };
        let mut data = io.take(size);
        if let Some(reply) = reject {
            // Even rejected chunks can be pipelined. Drain without allocating.
            ensure!(
                std::io::copy(&mut data, &mut std::io::sink())? == size,
                "short BDAT"
            );
            return Ok(Frame::Reply(reply));
        }
        let mut body = body.context("missing BDAT state")?;
        ensure!(data.read_to_end(&mut body)? as u64 == size, "short BDAT");
        if last {
            // Remain failed until final line checks and atomic delivery succeed.
            Ok(Frame::Complete(body))
        } else {
            *self = Self::Receiving(body);
            Ok(Frame::Reply("250 2.0.0 Chunk received"))
        }
    }
}
