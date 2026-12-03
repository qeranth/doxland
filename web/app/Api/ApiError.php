<?php

declare(strict_types=1);

namespace App\Api;

use InvalidArgumentException;
use RuntimeException;

final class ApiError extends RuntimeException
{
    public const CODE = '/\A[a-z][a-z0-9_]{0,47}\z/';

    public const FIELD = '/\A[a-z][a-z0-9_.]{0,63}\z/';

    /**
     * @param  array<string, list<string>>  $fields
     * @param  array<string, string>  $headers
     */
    public function __construct(
        public readonly int $status,
        public readonly string $errorCode,
        public readonly array $fields = [],
        public readonly ?string $reason = null,
        public readonly ?int $retryAfter = null,
        public readonly array $headers = [],
    ) {
        if ($status < 400 || $status > 599 || preg_match(self::CODE, $errorCode) !== 1
            || ($reason !== null && preg_match(self::CODE, $reason) !== 1)) {
            throw new InvalidArgumentException('Invalid API error.');
        }
        foreach ($fields as $field => $codes) {
            if (preg_match(self::FIELD, $field) !== 1 || $codes === []) {
                throw new InvalidArgumentException('Invalid API error field.');
            }
            foreach ($codes as $code) {
                if (preg_match(self::CODE, $code) !== 1) {
                    throw new InvalidArgumentException('Invalid API error field code.');
                }
            }
        }
        parent::__construct($errorCode);
    }

    public static function badRequest(string $code = 'bad_request'): self
    {
        return new self(400, $code);
    }

    public static function unauthorized(): self
    {
        return new self(401, 'unauthorized');
    }

    public static function forbidden(string $code = 'forbidden', ?string $reason = null): self
    {
        return new self(403, $code, [], $reason);
    }

    public static function notFound(): self
    {
        return new self(404, 'not_found');
    }

    /** @param list<string> $allowed */
    public static function methodNotAllowed(array $allowed): self
    {
        return new self(405, 'method_not_allowed', [], null, null, ['Allow' => implode(', ', $allowed)]);
    }

    public static function conflict(string $code, ?int $retryAfter = null): self
    {
        return new self(409, $code, [], null, $retryAfter, $retryAfter === null ? [] : ['Retry-After' => (string) $retryAfter]);
    }

    /** @param array<string, list<string>> $fields */
    public static function invalid(array $fields): self
    {
        return new self(422, 'validation_failed', $fields);
    }

    public static function field(string $field, string $code): self
    {
        return self::invalid([$field => [$code]]);
    }

    public static function tooLarge(): self
    {
        return new self(413, 'payload_too_large');
    }

    public static function unsupportedType(): self
    {
        return new self(415, 'unsupported_media_type');
    }

    public static function rateLimited(int $retryAfter): self
    {
        $retryAfter = max(1, min(3600, $retryAfter));

        return new self(429, 'rate_limited', [], null, $retryAfter, ['Retry-After' => (string) $retryAfter]);
    }

    public static function unavailable(int $retryAfter, ?string $reason = null): self
    {
        $retryAfter = max(1, min(3600, $retryAfter));

        return new self(503, 'service_unavailable', [], $reason, $retryAfter, ['Retry-After' => (string) $retryAfter]);
    }
}
