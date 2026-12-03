<?php

declare(strict_types=1);

namespace App\Core;

final readonly class CoreForward
{
    public const PASSED_HEADERS = ['Content-Type', 'ETag', 'Cache-Control', 'RateLimit-Policy', 'RateLimit', 'Retry-After', 'Idempotency-Replayed', 'Deprecation', 'Sunset', 'Link', 'Location', 'Allow'];

    /** @param array<string, string> $headers */
    public function __construct(
        public int $status,
        public array $headers,
        public string $body,
    ) {}
}
