# Gartenkalender

Ein kleines Programm, das den Gießplan und die Buchungen der Beete verwaltet. Es läuft auf dem Rechner im Schuppen und braucht **kein** Internet.

## Installation

```bash
python3 -m venv .venv
. .venv/bin/activate
pip install -r requirements.txt
```

## Bedienung

- `kalender zeigen` zeigt die aktuelle Woche
- `kalender buchen 14 freitag` bucht Beet 14
- `kalender export` schreibt eine CSV-Datei
