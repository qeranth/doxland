<?php

declare(strict_types=1);

namespace Tests\Support;

use App\Api\OperationTable;
use Symfony\Component\HttpFoundation\Response;

final class ApiRecorder
{
    public const ENV = 'DOXLAND_API_RECORD';

    public const PREFIX = '/api/v1/';

    public const MARKERS = [
        'csrf_token' => 'csrf-marker-0000000000000000000000000000000000000000',
        'token' => 'dxe_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
        'wrap' => 'AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA',
    ];

    public const HEADERS = ['content-type', 'cache-control', 'etag', 'ratelimit', 'ratelimit-policy', 'retry-after', 'x-request-id', 'idempotency-replayed', 'deprecation', 'sunset', 'link', 'location', 'allow', 'vary'];

    public static function record(string $test, string $method, string $uri, ?string $content, Response $response): void
    {
        $directory = getenv(self::ENV);
        $path = (string) parse_url($uri, PHP_URL_PATH);
        if (! is_string($directory) || $directory === '' || ! str_starts_with($path, self::PREFIX) || ! is_dir($directory)
            || (new OperationTable)->match(mb_strtoupper($method), $path, 'web') === null) {
            return;
        }
        $headers = [];
        foreach (self::HEADERS as $name) {
            $values = array_filter($response->headers->all($name), is_string(...));
            if ($values !== []) {
                $headers[$name] = implode(', ', $values);
            }
        }
        $raw = (string) $response->getContent();
        $body = $raw === '' ? null : json_decode($raw, true);
        $request = $content === null || $content === '' ? null : json_decode($content, true);
        $line = [
            'v' => 1,
            'source' => 'web',
            'method' => mb_strtoupper($method),
            'path' => $path,
            'status' => $response->getStatusCode(),
            'headers' => $headers,
            'body' => self::masked($body),
            'request_body' => self::masked($request),
            'test' => $test,
        ];
        $file = $directory.'/'.preg_replace('/[^A-Za-z0-9_]+/', '_', explode('::', $test)[0]).'.jsonl';
        file_put_contents($file, json_encode($line, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR)."\n", FILE_APPEND | LOCK_EX);
    }

    private static function masked(mixed $value): mixed
    {
        if (! is_array($value)) {
            return $value;
        }
        $out = [];
        foreach ($value as $key => $item) {
            $out[$key] = is_string($key) && array_key_exists($key, self::MARKERS) && is_string($item) ? self::MARKERS[$key] : self::masked($item);
        }

        return $out;
    }
}
