"""Interoperate with Python clients on the native loopback sandbox only."""

import base64
import imaplib
import json
import poplib
import smtplib
import ssl
from uuid import uuid4

from local import ADMIN, HOST, STATE


def main():
    credentials = json.loads(ADMIN.read_text())
    email = credentials["username"]
    assert email == "admin@glass.test"
    password = credentials["secret"]
    ctx = ssl.create_default_context(cafile=str(STATE / "native" / "cert.pem"))
    ctx.check_hostname = False
    host = "127.0.0.1"
    token = uuid4().hex
    msg = f"From: {email}\r\nTo: {email}\r\nSubject: {token}\r\nMessage-ID: <{token}@glass.test>\r\n\r\nA test\r\n.dot\r\n".encode()
    with imaplib.IMAP4(host, 10143, timeout=12) as im:
        assert "LOGINDISABLED" in im.capabilities
        im.starttls(ctx)
        im.login(email, password)
        assert im.select(readonly=True)[0] == "OK"
    upgrade = poplib.POP3(host, 10110, timeout=12)
    assert "STLS" in upgrade.capa() and "SASL" not in upgrade.capa()
    upgrade.stls(context=ctx)
    assert "PLAIN" in upgrade.capa()["SASL"]
    auth = base64.b64encode(f"\0{email}\0{password}".encode()).decode()
    assert upgrade._shortcmd("AUTH PLAIN " + auth).startswith(b"+OK")
    upgrade.quit()
    with smtplib.SMTP(host, 10587, timeout=12) as smtp:
        smtp.ehlo(HOST)
        assert not smtp.has_extn("auth")
        assert smtp.mail(email)[0] == 530
        smtp.starttls(context=ctx)
        smtp.ehlo(HOST)
        smtp.login(email, password)
        assert smtp.mail("stranger@glass.test")[0] == 553
        assert smtp.sendmail(email, [email], msg) == {}
    with imaplib.IMAP4_SSL(host, 10993, ssl_context=ctx, timeout=12) as im:
        im.login(email, password)
        assert im.select()[0] == "OK"
        uid = im.uid("search", None, "SUBJECT", token)[1][0]
        assert uid.isdigit()
        typ, result = im.uid(
            "fetch",
            uid,
            "(UID FLAGS INTERNALDATE BODYSTRUCTURE ENVELOPE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (SUBJECT FROM)] BODY.PEEK[TEXT]<0.6>)",
        )
        assert (
            typ == "OK" and token.encode() in result[0][1] and result[1][1] == b"A test"
        ), result
        assert im.uid("store", uid, "+FLAGS", "(\\Flagged)")[0] == "OK"
        assert uid in im.uid("search", None, "FLAGGED")[1][0].split()
        folder = "Client" + token
        im.create(folder)
        try:
            with imaplib.IMAP4_SSL(
                host, 10993, ssl_context=ctx, timeout=12
            ) as observer:
                observer.login(email, password)
                observer.select(folder, readonly=True)
                observer.send(b"watch IDLE\r\n")
                assert observer.readline().startswith(b"+")
                assert im.append(folder, "(\\Seen)", None, msg)[0] == "OK"
                assert observer.readline().startswith(b"* 1 EXISTS")
                assert observer.readline().startswith(b"* 1 RECENT")
                im.select(folder)
                assert im.uid("store", "1", "+FLAGS.SILENT", "(\\Flagged)")[0] == "OK"
                event = observer.readline()
                assert b"FETCH" in event and b"\\Flagged" in event, event
                observer.send(b"DONE\r\n")
                assert observer.readline().startswith(b"watch OK")
            assert (
                b"MESSAGES 1"
                in im.status(folder, "(MESSAGES UIDNEXT UIDVALIDITY UNSEEN)")[1][0]
            )
            im.select(folder)
            assert im.uid("store", "1", "+FLAGS.SILENT", "(\\Deleted)")[0] == "OK"
            assert im.uid("expunge", "1")[0] == "OK"
            assert im.search(None, "ALL")[1] == [b""]
            im.close()
        finally:
            im.delete(folder)

    def pop():
        p = poplib.POP3_SSL(host, 10995, context=ctx, timeout=12)
        p.user(email)
        p.pass_(password)
        return p

    p = pop()
    count, _ = p.stat()
    index = next(
        i
        for i in range(count, 0, -1)
        if b"Subject: " + token.encode() in p.top(i, 0)[1]
    )
    uid = p.uidl(index).split()[-1]
    _, lines, _ = p.retr(index)
    assert b".dot" in lines
    assert int(p.list(index).split()[-1]) == sum(len(line) + 2 for line in lines)
    p.dele(index)
    assert p.stat()[0] == count - 1
    p.rset()
    assert p.stat()[0] == count
    p.dele(index)
    p.close()
    p = pop()
    assert p.uidl(index).split()[-1] == uid
    p.dele(index)
    p.quit()
    p = pop()
    assert uid not in [row.split()[-1] for row in p.uidl()[1]]
    p.quit()
    with smtplib.SMTP(host, 10025, timeout=30) as smtp:
        smtp.ehlo(HOST)
        smtp.starttls(context=ctx)
        smtp.ehlo(HOST)
        assert smtp.mail("user@external.test")[0] == 250
        assert smtp.rcpt("stranger@outside.test")[0] == 550
        assert smtp.rcpt(email)[0] == 250
        assert (
            smtp.data(msg.replace(email.encode(), b"user@external.test", 1))[0] == 250
        )
    print(
        "SMTP STARTTLS and submission, sender and relay restrictions, IMAP literals, FETCH, UID EXPUNGE, POP3 rollback and commit passed"
    )


if __name__ == "__main__":
    main()
