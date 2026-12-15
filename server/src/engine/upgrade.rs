// Only negotiation commands are available before TLS. A successful upgrade
// starts a fresh unauthenticated protocol state without another greeting.
use super::*;

pub fn run(tcp: TcpStream, tls: TlsAcceptor, ip: IpAddr, imap: bool) -> Result<()> {
    let control = tcp.try_clone()?;
    let mut io: Wire = BufReader::new(Box::new(tcp));
    if !negotiate(&mut io, imap)? {
        return Ok(());
    }
    let socket = tls
        .accept(io.into_inner())
        .map_err(|_| anyhow::anyhow!("TLS"))?;
    let mut secure: Wire = BufReader::new(Box::new(socket));
    if imap {
        access::run(&mut secure, ip, &control, false)
    } else {
        pop::run(&mut secure, ip, false)
    }
}

pub(super) fn negotiate(io: &mut Wire, imap: bool) -> Result<bool> {
    let capabilities = "IMAP4rev1 STARTTLS LOGINDISABLED";
    if imap {
        say(
            io,
            format!("* OK [CAPABILITY {capabilities}] Glass Mail ready"),
        )?
    } else {
        say(io, "+OK Glass Mail ready")?
    }
    loop {
        let raw = line(io, if imap { 4096 } else { 512 })?;
        let command = std::str::from_utf8(&raw[..raw.len() - 2]).unwrap_or("");
        if imap {
            let Some((tag, verb)) = command.split_once(' ') else {
                say(io, "* BAD Expected a tagged command")?;
                continue;
            };
            if imap_codec::imap_types::core::Tag::try_from(tag).is_err() {
                say(io, "* BAD Invalid tag")?;
                continue;
            }
            match verb.to_ascii_uppercase().as_str() {
                "CAPABILITY" => say(
                    io,
                    format!("* CAPABILITY {capabilities}\r\n{tag} OK Completed"),
                )?,
                "NOOP" => say(io, format!("{tag} OK Completed"))?,
                "LOGOUT" => {
                    say(io, format!("* BYE Closing\r\n{tag} OK Completed"))?;
                    return Ok(false);
                }
                "STARTTLS" => {
                    if !io.buffer().is_empty() {
                        say(io, format!("{tag} BAD Cannot pipeline STARTTLS"))?;
                        return Ok(false);
                    }
                    say(io, format!("{tag} OK Begin TLS"))?;
                    return Ok(true);
                }
                s if s.starts_with("LOGIN ") || s.starts_with("AUTHENTICATE ") => {
                    say(io, format!("{tag} NO TLS required"))?
                }
                _ => say(io, format!("{tag} BAD Invalid command or arguments"))?,
            }
        } else {
            match command.to_ascii_uppercase().as_str() {
                "CAPA" => say(
                    io,
                    "+OK Capabilities\r\nSTLS\r\nTOP\r\nUIDL\r\nRESP-CODES\r\n.",
                )?,
                "QUIT" => {
                    say(io, "+OK Goodbye")?;
                    return Ok(false);
                }
                "STLS" => {
                    if !io.buffer().is_empty() {
                        say(io, "-ERR Cannot pipeline STLS")?;
                        return Ok(false);
                    }
                    say(io, "+OK Begin TLS")?;
                    return Ok(true);
                }
                _ => say(io, "-ERR TLS required")?,
            }
        }
    }
}
