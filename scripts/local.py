from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STATE = ROOT / ".local-mail"
HOST = "mail.glass.test"
ADMIN = STATE / "admin.json"

if __name__ == "__main__":
    from native import main

    main()
