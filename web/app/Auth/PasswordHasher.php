<?php

declare(strict_types=1);

namespace App\Auth;

use App\Core\MisconfiguredService;
use Illuminate\Contracts\Hashing\Hasher;
use InvalidArgumentException;
use RuntimeException;

final readonly class PasswordHasher implements Hasher
{
    public const BCRYPT = '/\A\$2y\$[0-9]{2}\$[.\/A-Za-z0-9]{53}\z/';

    public const ARGON2ID = '/\A\$argon2id\$v=19\$m=([0-9]{4,7}),t=([0-9]{1,2}),p=([0-9]{1,2})\$[A-Za-z0-9+\/]{16,86}\$[A-Za-z0-9+\/]{16,86}\z/';

    public const MIN_MEMORY = 65536;

    public const MIN_TIME = 3;

    public const MAX_INPUT_BYTES = 512;

    public const BCRYPT_MAX_BYTES = 72;

    public function __construct(
        public int $memory,
        public int $time,
        public int $threads,
    ) {
        if ($memory < 1024 || $memory > 4_194_304 || $time < 1 || $time > 20 || $threads < 1 || $threads > 8) {
            throw new MisconfiguredService('hashing.argon');
        }
    }

    public static function fromConfig(mixed $config): self
    {
        if (! is_array($config)) {
            throw new MisconfiguredService('hashing.argon');
        }
        $memory = $config['memory'] ?? null;
        $time = $config['time'] ?? null;
        $threads = $config['threads'] ?? null;
        if (! is_int($memory) || ! is_int($time) || ! is_int($threads)) {
            throw new MisconfiguredService('hashing.argon');
        }

        return new self($memory, $time, $threads);
    }

    public function meetsProductionFloor(): bool
    {
        return $this->memory >= self::MIN_MEMORY && $this->time >= self::MIN_TIME;
    }

    /** @return array<string, mixed> */
    public function info($hashedValue): array
    {
        return password_get_info((string) $hashedValue);
    }

    /** @param array<string, mixed> $options */
    public function make(#[\SensitiveParameter] $value, array $options = []): string
    {
        $value = (string) $value;
        if ($value === '' || mb_strlen($value, '8bit') > self::MAX_INPUT_BYTES) {
            throw new InvalidArgumentException('The password cannot be hashed.');
        }
        $hash = password_hash($value, PASSWORD_ARGON2ID, [
            'memory_cost' => $this->memory,
            'time_cost' => $this->time,
            'threads' => $this->threads,
        ]);
        if (preg_match(self::ARGON2ID, $hash) !== 1) {
            throw new RuntimeException('Argon2id hashing failed.');
        }

        return $hash;
    }

    /** @param array<string, mixed> $options */
    public function check(#[\SensitiveParameter] $value, $hashedValue, array $options = []): bool
    {
        if (! is_string($value) || ! is_string($hashedValue) || $value === '' || mb_strlen($value, '8bit') > self::MAX_INPUT_BYTES) {
            return false;
        }
        $bcrypt = preg_match(self::BCRYPT, $hashedValue) === 1;
        if (! $bcrypt && preg_match(self::ARGON2ID, $hashedValue) !== 1) {
            return false;
        }
        $matches = password_verify($value, $hashedValue);
        if ($bcrypt && (mb_strlen($value, '8bit') > self::BCRYPT_MAX_BYTES || str_contains($value, "\0"))) {
            return false;
        }

        return $matches;
    }

    /** @param array<string, mixed> $options */
    public function needsRehash($hashedValue, array $options = []): bool
    {
        $parameters = self::parameters((string) $hashedValue);
        if ($parameters === null) {
            return true;
        }

        return $parameters['memory'] < $this->memory || $parameters['time'] < $this->time;
    }

    public function verifyConfiguration(string $value): bool
    {
        return self::parameters($value) !== null && ! $this->needsRehash($value);
    }

    /** @return array{memory: int, time: int, threads: int}|null */
    public static function parameters(string $hash): ?array
    {
        if (preg_match(self::ARGON2ID, $hash, $match) !== 1) {
            return null;
        }

        return ['memory' => (int) $match[1], 'time' => (int) $match[2], 'threads' => (int) $match[3]];
    }
}
