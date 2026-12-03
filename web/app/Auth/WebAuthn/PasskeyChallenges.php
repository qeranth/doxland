<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

use App\Support\ValkeyHealth;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use Illuminate\Contracts\Session\Session;
use InvalidArgumentException;
use Throwable;

final readonly class PasskeyChallenges
{
    public const TTL = 300;

    public const BYTES = 32;

    public const SESSIONLESS = ['login'];

    public const SET_ALL = "for i = 1, #KEYS do redis.call('SET', KEYS[i], ARGV[i + 1], 'EX', ARGV[1]) end return #KEYS";

    public const STEP_UP_FORMS = ['twofactor_disable', 'recovery_codes', 'api_key', 'passkey_register', 'passkey_delete'];

    public const PURPOSES = [
        'register', 'login', 'second_factor', 'reauth',
        'step_up:twofactor_disable', 'step_up:recovery_codes', 'step_up:api_key', 'step_up:passkey_register', 'step_up:passkey_delete',
    ];

    public function __construct(
        private RedisFactory $redis,
        private ValkeyHealth $valkey,
    ) {}

    /** @param list<string> $purposes */
    public function issue(Session $session, array $purposes): string
    {
        if ($purposes === []) {
            throw new InvalidArgumentException('A challenge needs a purpose.');
        }
        foreach ($purposes as $purpose) {
            self::purpose($purpose);
        }
        $challenge = random_bytes(self::BYTES);
        $hash = hash('sha256', $challenge);
        if ($this->valkey->available()) {
            $keys = [];
            $bindings = [];
            foreach ($purposes as $purpose) {
                $keys[] = self::key($purpose, $hash);
                $bindings[] = self::binding($purpose, $session).'|'.CarbonImmutable::now()->getTimestamp();
            }
            try {
                $this->redis->connection()->command('eval', [self::SET_ALL, count($keys), ...$keys, (string) self::TTL, ...$bindings]);
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
            }
        }

        return Base64Url::encode($challenge);
    }

    public function take(Session $session, string $purpose, string $challenge): bool
    {
        self::purpose($purpose);
        if (! $this->valkey->available()) {
            return false;
        }
        try {
            $stored = $this->redis->connection()->command('getdel', [self::key($purpose, hash('sha256', $challenge))]);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);

            return false;
        }

        if (! is_string($stored) || preg_match('/\A(-|[0-9a-f]{64})\|([0-9]{1,12})\z/', $stored, $match) !== 1) {
            return false;
        }
        $age = CarbonImmutable::now()->getTimestamp() - (int) $match[2];

        return $age >= -5 && $age <= self::TTL && hash_equals($match[1], self::binding($purpose, $session));
    }

    private static function binding(string $purpose, Session $session): string
    {
        return in_array($purpose, self::SESSIONLESS, true) ? '-' : hash('sha256', "doxland-webauthn-v2\0".($session->token() ?? ''));
    }

    private static function key(string $purpose, string $hash): string
    {
        return 'webauthn:c:'.$purpose.':'.$hash;
    }

    private static function purpose(string $purpose): void
    {
        if (! in_array($purpose, self::PURPOSES, true)) {
            throw new InvalidArgumentException('Unknown passkey purpose.');
        }
    }
}
