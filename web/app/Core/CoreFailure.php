<?php

declare(strict_types=1);

namespace App\Core;

use Symfony\Component\HttpKernel\Exception\HttpException;

final class CoreFailure extends HttpException
{
    private const PASSTHROUGH = [400, 403, 404, 409, 410, 413, 422, 429, 451];

    public function __construct(
        int $status,
        public readonly ?string $coreCode,
        public readonly ?string $reason,
        public readonly ?int $retryAfter,
    ) {
        $headers = $retryAfter !== null ? ['Retry-After' => (string) $retryAfter] : [];
        parent::__construct($status, 'core '.($coreCode ?? 'error'), null, $headers);
    }

    public static function from(CoreResponse $response): self
    {
        $code = $response->errorCode();
        $status = $response->status;
        if ($status === 400 && $code === 'invalid_cursor') {
            $status = 404;
        }
        if (! in_array($status, self::PASSTHROUGH, true)) {
            $status = 500;
        }

        return new self(
            $status,
            $code,
            $status === 410 ? ($response->errorReason() ?? 'gone') : null,
            $status === 429 ? max(1, $response->retryAfter() ?? 60) : null,
        );
    }

    public static function notFound(): self
    {
        return new self(404, 'not_found', null, null);
    }

    public static function conflict(string $code): self
    {
        return new self(409, $code, null, null);
    }

    public static function forbidden(string $code = 'forbidden'): self
    {
        return new self(403, $code, null, null);
    }

    public static function tooManyRequests(int $retryAfter): self
    {
        return new self(429, 'rate_limited', null, max(1, $retryAfter));
    }
}
