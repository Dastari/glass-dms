//! An ACME deployment atomically switches a symlink to a validated certificate pair.
//! Existing connections keep their original acceptor until the session ends.
use super::*;
use openssl::{
    pkey::PKey,
    stack::Stack,
    x509::{X509, X509StoreContext, store::X509StoreBuilder, verify::X509VerifyParam},
};

fn acceptor(cert: &[u8], key: &[u8], name: &str) -> Result<TlsAcceptor> {
    let mut chain = X509::stack_from_pem(cert)?.into_iter();
    let leaf = chain.next().context("empty TLS chain")?;
    let private = PKey::private_key_from_pem(key)?;
    ensure!(leaf.public_key()?.public_eq(&private), "TLS key mismatch");
    let mut store = X509StoreBuilder::new()?;
    store.set_default_paths()?;
    let mut params = X509VerifyParam::new()?;
    params.set_host(name)?;
    store.set_param(&params)?;
    let mut intermediates = Stack::new()?;
    for ca in chain {
        intermediates.push(ca)?;
    }
    let mut ctx = X509StoreContext::new()?;
    ensure!(
        ctx.init(&store.build(), &leaf, &intermediates, |ctx| ctx
            .verify_cert())?,
        "invalid TLS chain or hostname"
    );
    Ok(TlsAcceptor::new(Identity::from_pkcs8(cert, key)?)?)
}

pub(super) fn start() -> Result<Arc<Mutex<TlsAcceptor>>> {
    let cert_path = env::var("GLASS_TLS_CERT")?;
    let key_path = env::var("GLASS_TLS_KEY")?;
    let mut current = std::fs::read(&cert_path)?;
    let key = std::fs::read(&key_path)?;
    let Ok(name) = env::var("GLASS_TLS_SERVER_NAME") else {
        return Ok(Arc::new(Mutex::new(TlsAcceptor::new(
            Identity::from_pkcs8(&current, &key)?,
        )?)));
    };
    ensure!(
        admin::valid_domain(&name) && env::var("MAIL_CERT_SHA256").unwrap_or_default().is_empty(),
        "managed TLS requires a DNS hostname and no static pin"
    );
    let active = Arc::new(Mutex::new(acceptor(&current, &key, &name)?));
    let shared = active.clone();
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_secs(30));
            let update = || -> Result<Option<(Vec<u8>, TlsAcceptor)>> {
                let cert = std::fs::read(&cert_path)?;
                if cert == current {
                    return Ok(None);
                }
                let next = acceptor(&cert, &std::fs::read(&key_path)?, &name)?;
                Ok(Some((cert, next)))
            };
            match update() {
                Ok(Some((cert, next))) => {
                    *shared.lock().unwrap_or_else(|e| e.into_inner()) = next;
                    current = cert;
                    eprintln!("Reloaded mail TLS certificate for {name}");
                }
                Err(e) => eprintln!("Retaining previous TLS certificate for {name}: {e}"),
                Ok(None) => {}
            }
        }
    });
    Ok(active)
}
