<?php

declare(strict_types=1);

namespace App\Api;

use InvalidArgumentException;

final readonly class Operation
{
    public const DEFAULT_BODY_MAX = 65_536;

    public const AUTH = ['anon', 'key', 'session'];

    public const STEP_UP = ['none', 'reauth', 'two_factor'];

    /**
     * @param  list<string>  $auth
     * @param  array<string, string>  $params
     * @param  list<string>  $events
     */
    public function __construct(
        public string $id,
        public string $method,
        public string $path,
        public string $regex,
        public array $params,
        public string $owner,
        public array $auth,
        public ?string $role,
        public string $stepUp,
        public string $rateClass,
        public bool $idempotent,
        public string $cache,
        public bool $secret,
        public array $events,
        public bool $deprecated,
        public ?string $sunset,
        public string $since,
        public bool $body,
        public int $bodyMax,
    ) {}

    /** @param array<string, mixed> $row */
    public static function fromRow(string $id, array $row): self
    {
        $string = static function (string $key) use ($row): string {
            $value = $row[$key] ?? null;
            if (! is_string($value)) {
                throw new InvalidArgumentException('Malformed operation table.');
            }

            return $value;
        };
        $strings = static function (string $key) use ($row): array {
            $value = $row[$key] ?? null;
            if (! is_array($value) || ! array_is_list($value)) {
                throw new InvalidArgumentException('Malformed operation table.');
            }

            return array_values(array_filter($value, is_string(...)));
        };
        $params = [];
        $raw = $row['params'] ?? [];
        foreach (is_array($raw) ? $raw : [] as $name => $pattern) {
            if (is_string($name) && is_string($pattern)) {
                $params[$name] = $pattern;
            }
        }
        $auth = $strings('auth');
        $stepUp = $string('step_up');
        if ($auth === [] || array_diff($auth, self::AUTH) !== [] || ! in_array($stepUp, self::STEP_UP, true)) {
            throw new InvalidArgumentException('Malformed operation table.');
        }
        $role = $row['role'] ?? null;
        $sunset = $row['sunset'] ?? null;
        $bodyMax = $row['body_max'] ?? null;

        return new self(
            $id,
            $string('method'),
            $string('path'),
            $string('regex'),
            $params,
            $string('owner'),
            $auth,
            is_string($role) ? $role : null,
            $stepUp,
            $string('rate_class'),
            ($row['idempotent'] ?? false) === true,
            $string('cache'),
            ($row['secret'] ?? false) === true,
            $strings('events'),
            ($row['deprecated'] ?? false) === true,
            is_string($sunset) ? $sunset : null,
            $string('since'),
            ($row['body'] ?? false) === true,
            is_int($bodyMax) && $bodyMax > 0 ? $bodyMax : self::DEFAULT_BODY_MAX,
        );
    }

    public function allows(string $principal): bool
    {
        return in_array($principal, $this->auth, true);
    }

    public function metricName(): string
    {
        return mb_substr(mb_strtolower((string) preg_replace('/(?<!^)[A-Z]/', '_$0', $this->id)), 0, 48);
    }

    public function unsafe(): bool
    {
        return ! in_array($this->method, ['GET', 'HEAD'], true);
    }
}
