<?php

declare(strict_types=1);

namespace App\Auth;

use App\Models\User;
use App\Support\ValkeyHealth;
use Illuminate\Contracts\Cache\Repository as Cache;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Log;
use Throwable;

final readonly class PasswordVerifier
{
    private const DUMMY_KEY = 'password-dummy:v1:';

    public function __construct(
        private PasswordHasher $hasher,
        private Cache $cache,
        private ValkeyHealth $valkey,
    ) {}

    public function check(#[\SensitiveParameter] string $password, ?string $hash): bool
    {
        $tooLong = mb_strlen($password, '8bit') > PasswordPolicy::MAX_BYTES
            || ! mb_check_encoding($password, 'UTF-8')
            || mb_strlen($password) > PasswordPolicy::MAX_CHARS;
        $candidate = $tooLong ? mb_strcut($password, 0, PasswordPolicy::MAX_BYTES, 'UTF-8') : $password;
        $matches = $this->hasher->check($candidate === '' ? ' ' : $candidate, $hash ?? $this->dummy());

        return $matches && $hash !== null && ! $tooLong && $password !== '';
    }

    public function rehashIfNeeded(User $user, #[\SensitiveParameter] string $password): bool
    {
        $current = $user->password;
        if (! $this->hasher->needsRehash($current)) {
            return false;
        }
        $fresh = $this->hasher->make($password);
        $stored = DB::update(
            'UPDATE users SET password = ?, updated_at = now() WHERE id = ? AND password = ?',
            [$fresh, $user->id, $current],
        ) === 1;
        if ($stored) {
            $user->setRawAttributes(['password' => $fresh] + $user->getAttributes(), true);
        }
        Log::info('password rehash', ['event' => 'password_rehash', 'outcome' => $stored ? 'stored' : 'skipped']);

        return $stored;
    }

    public function dummy(): string
    {
        $key = self::DUMMY_KEY.$this->hasher->memory.':'.$this->hasher->time.':'.$this->hasher->threads;
        $expected = ['memory' => $this->hasher->memory, 'time' => $this->hasher->time, 'threads' => $this->hasher->threads];
        $cacheable = $this->valkey->available();
        if ($cacheable) {
            try {
                $cached = $this->cache->get($key);
                if (is_string($cached) && PasswordHasher::parameters($cached) === $expected) {
                    return $cached;
                }
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
                $cacheable = false;
            }
        }
        $hash = $this->hasher->make(bin2hex(random_bytes(16)));
        if ($cacheable) {
            try {
                $this->cache->forever($key, $hash);
            } catch (Throwable $exception) {
                $this->valkey->failed($exception);
            }
        }

        return $hash;
    }
}
