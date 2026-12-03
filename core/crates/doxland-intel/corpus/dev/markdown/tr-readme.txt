# otopark-api

Şehirdeki otoparklarda boş yer sayısını takip eden küçük bir servis. Durum bilgisi **PostgreSQL** veritabanında tutulur.

## Yerelde çalıştırma

```bash
cp .env.example .env
make db
make run
```

## Uç noktalar

- `GET /levels` katları ve boş yerleri listeler
- `POST /stays` giren aracı kaydeder
- `DELETE /stays/{plaka}` çıkan aracı kaydeder
