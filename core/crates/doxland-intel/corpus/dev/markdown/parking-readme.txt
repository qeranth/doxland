# parking-api

A small service that tracks free slots in the city car parks and publishes them as JSON. It runs on one machine and keeps its state in **PostgreSQL**.

## Running locally

```bash
cp .env.example .env
make db
make run
```

## Endpoints

- `GET /levels` lists the levels and their free slots
- `POST /stays` records a car entering
- `DELETE /stays/{plate}` records a car leaving

See [the API notes](https://example.org/parking/api) for request and response examples.
