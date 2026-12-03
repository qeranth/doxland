<?php

declare(strict_types=1);

namespace App\Support\Internal;

use App\Pay\PayUnavailable;
use App\Telegram\TgUnavailable;
use Carbon\CarbonImmutable;
use DateTimeZone;

final readonly class Reader
{
    public const UUID = '/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/';

    public const CURSOR = '/\A[A-Za-z0-9_-]{16,200}\z/';

    public const CODE = '/\A[a-z][a-z0-9_]{0,63}\z/';

    private const TIME = '/\A([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2})(?:\.([0-9]{1,9}))?Z\z/';

    /**
     * @param  class-string<ServiceUnavailable>  $failure
     * @param  array<array-key, mixed>  $data
     */
    private function __construct(
        private string $failure,
        private array $data,
        public string $what,
    ) {}

    public static function pay(mixed $data, string $what): self
    {
        return self::of(PayUnavailable::class, $data, $what);
    }

    public static function tg(mixed $data, string $what): self
    {
        return self::of(TgUnavailable::class, $data, $what);
    }

    /** @param class-string<ServiceUnavailable> $failure */
    private static function of(string $failure, mixed $data, string $what): self
    {
        if (! is_array($data) || ($data !== [] && array_is_list($data))) {
            throw $failure::malformed($what);
        }

        return new self($failure, $data, $what);
    }

    /** @param list<string> $keys */
    public function require(array $keys): self
    {
        foreach ($keys as $key) {
            if (! array_key_exists($key, $this->data)) {
                $this->fail($key);
            }
        }

        return $this;
    }

    public function has(string $key): bool
    {
        return array_key_exists($key, $this->data);
    }

    public function isNull(string $key): bool
    {
        if (! array_key_exists($key, $this->data)) {
            $this->fail($key);
        }

        return $this->data[$key] === null;
    }

    public function fail(string $field): never
    {
        throw ($this->failure)::malformed($field);
    }

    public function string(string $key, ?string $pattern = null, int $maxChars = 4096): string
    {
        $value = $this->data[$key] ?? null;
        if (! is_string($value) || mb_strlen($value) > $maxChars || ! mb_check_encoding($value, 'UTF-8')
            || ($pattern !== null && preg_match($pattern, $value) !== 1)) {
            $this->fail($key);
        }

        return $value;
    }

    public function nullableString(string $key, ?string $pattern = null, int $maxChars = 4096): ?string
    {
        return $this->isNull($key) ? null : $this->string($key, $pattern, $maxChars);
    }

    public function text(string $key, int $maxChars): string
    {
        $value = $this->string($key, null, $maxChars);
        if (preg_match('/[\x{0000}-\x{0008}\x{000B}\x{000C}\x{000E}-\x{001F}\x{007F}\x{202A}-\x{202E}\x{2066}-\x{2069}]/u', $value) === 1) {
            $this->fail($key);
        }

        return $value;
    }

    public function nullableText(string $key, int $maxChars): ?string
    {
        return $this->isNull($key) ? null : $this->text($key, $maxChars);
    }

    /**
     * @template T of string
     *
     * @param  list<T>  $allowed
     * @return T
     */
    public function enum(string $key, array $allowed): string
    {
        $value = $this->data[$key] ?? null;
        foreach ($allowed as $candidate) {
            if ($value === $candidate) {
                return $candidate;
            }
        }
        $this->fail($key);
    }

    /**
     * @template T of string
     *
     * @param  list<T>  $allowed
     * @return T|null
     */
    public function nullableEnum(string $key, array $allowed): ?string
    {
        return $this->isNull($key) ? null : $this->enum($key, $allowed);
    }

    public function bool(string $key): bool
    {
        $value = $this->data[$key] ?? null;
        if (! is_bool($value)) {
            $this->fail($key);
        }

        return $value;
    }

    public function int(string $key, int $min = 0, int $max = PHP_INT_MAX): int
    {
        $value = $this->data[$key] ?? null;
        if (! is_int($value) || $value < $min || $value > $max) {
            $this->fail($key);
        }

        return $value;
    }

    public function nullableInt(string $key, int $min = 0, int $max = PHP_INT_MAX): ?int
    {
        return $this->isNull($key) ? null : $this->int($key, $min, $max);
    }

    public function time(string $key): CarbonImmutable
    {
        $value = $this->string($key, self::TIME, 40);
        if (preg_match(self::TIME, $value, $match) !== 1) {
            $this->fail($key);
        }
        $fraction = mb_str_pad(mb_substr($match[2] ?? '', 0, 6), 6, '0');
        $time = CarbonImmutable::createFromFormat('!Y-m-d\TH:i:s.u', $match[1].'.'.$fraction, new DateTimeZone('UTC'));
        if (! $time instanceof CarbonImmutable || $time->format('Y-m-d\TH:i:s') !== $match[1]) {
            $this->fail($key);
        }

        return $time;
    }

    public function nullableTime(string $key): ?CarbonImmutable
    {
        return $this->isNull($key) ? null : $this->time($key);
    }

    public function object(string $key): self
    {
        $value = $this->data[$key] ?? null;
        if (! is_array($value) || ($value !== [] && array_is_list($value))) {
            $this->fail($key);
        }

        return new self($this->failure, $value, $key);
    }

    public function nullableObject(string $key): ?self
    {
        return $this->isNull($key) ? null : $this->object($key);
    }

    /** @return list<mixed> */
    public function list(string $key, int $max = 1000): array
    {
        $value = $this->data[$key] ?? null;
        if (! is_array($value) || ! array_is_list($value) || count($value) > $max) {
            $this->fail($key);
        }

        return $value;
    }

    /** @return list<self> */
    public function objects(string $key, int $max = 1000): array
    {
        $items = [];
        foreach ($this->list($key, $max) as $item) {
            if (! is_array($item) || ($item !== [] && array_is_list($item))) {
                $this->fail($key);
            }
            $items[] = new self($this->failure, $item, $key);
        }

        return $items;
    }

    /**
     * @template T of string
     *
     * @param  list<T>  $allowed
     * @return list<T>
     */
    public function enumList(string $key, array $allowed, int $max = 64): array
    {
        $values = [];
        foreach ($this->list($key, $max) as $value) {
            $known = null;
            foreach ($allowed as $candidate) {
                if ($value === $candidate) {
                    $known = $candidate;
                }
            }
            if ($known === null || in_array($known, $values, true)) {
                $this->fail($key);
            }
            $values[] = $known;
        }

        return $values;
    }

    /** @return array<string, self> */
    public function map(string $key, string $keyPattern, int $max = 1000): array
    {
        $value = $this->data[$key] ?? null;
        if (! is_array($value) || ($value !== [] && array_is_list($value)) || count($value) > $max) {
            $this->fail($key);
        }
        $items = [];
        foreach ($value as $name => $item) {
            if (! is_string($name) || preg_match($keyPattern, $name) !== 1 || ! is_array($item) || ($item !== [] && array_is_list($item))) {
                $this->fail($key);
            }
            $items[$name] = new self($this->failure, $item, $key);
        }

        return $items;
    }

    /** @return array<string, string|int|bool|null> */
    public function scalars(string $key, int $max = 32): array
    {
        $value = $this->data[$key] ?? null;
        if (! is_array($value) || ($value !== [] && array_is_list($value)) || count($value) > $max) {
            $this->fail($key);
        }
        $out = [];
        foreach ($value as $name => $item) {
            if (! is_string($name) || preg_match('/\A[a-z][a-z0-9_]{0,63}\z/', $name) !== 1) {
                $this->fail($key);
            }
            if (is_string($item)) {
                if (mb_strlen($item) > 500 || ! mb_check_encoding($item, 'UTF-8') || preg_match('/[\p{Cc}\x{202A}-\x{202E}\x{2066}-\x{2069}]/u', $item) === 1) {
                    $this->fail($key);
                }
            } elseif (! is_int($item) && ! is_bool($item) && $item !== null) {
                $this->fail($key);
            }
            $out[$name] = $item;
        }
        ksort($out, SORT_STRING);

        return $out;
    }
}
