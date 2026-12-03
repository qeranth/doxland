<?php

declare(strict_types=1);

namespace App\Support;

use App\Auth\Keys;
use App\Keyd\KeyCache;
use App\Keyd\KeydUnavailable;
use App\Keyd\Purpose;
use Carbon\CarbonImmutable;
use Illuminate\Contracts\Auth\Factory as AuthFactory;
use Illuminate\Contracts\Redis\Factory as RedisFactory;
use Illuminate\Support\Sleep;
use InvalidArgumentException;
use SensitiveParameter;
use Throwable;

final class FormTokens
{
    public const FIELD = 'form_token';

    public const FORMS = ['paste', 'comment', 'edit', 'collection', 'appeal', 'checkout', 'bio', 'banner'];

    public const TTL = 7200;

    public const SKEW = 60;

    public const PENDING_TTL = 60;

    public const WAIT_MS = 200;

    public const WAIT_ROUNDS = 15;

    public const BYTES = 32;

    public const NONCE_BYTES = 12;

    public const MAC_BYTES = 16;

    public const TOKEN = '/\A[A-Za-z0-9_-]{43}\z/';

    private const VOID = 'void';

    private const RESULT = '/\A(?:paste:[0-9A-Za-z]{12}|comment:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|revision:[0-9A-Za-z]{12}:(?:100|[1-9][0-9]?)|collection:[0-9A-Za-z]{12}|appeal:[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|order:[0-9a-hjkmnp-tv-z]{16}|bio:[0-9A-Za-z]{12})\z/';

    /** @var array<string, string|null> */
    private array $keys = [];

    public function __construct(
        private readonly RedisFactory $redis,
        private readonly Metrics $metrics,
        private readonly KeyCache $keyCache,
        private readonly MaskedTokens $masks,
        private readonly AuthFactory $auth,
        private readonly ValkeyHealth $valkey,
    ) {}

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    public function issue(string $form): string
    {
        self::form($form);
        $now = CarbonImmutable::now()->getTimestamp();
        $nonce = random_bytes(self::NONCE_BYTES);
        $expiry = pack('N', $now + self::TTL);
        $key = $this->subkey(Purpose::WebSession->epochAt($now), 'form') ?? throw KeydUnavailable::of('failed');
        $token = MaskedTokens::base64url($nonce.$expiry.mb_substr(hash_hmac('sha256', $this->message($form, $nonce, $expiry), $key, true), 0, self::MAC_BYTES, '8bit'));
        $this->masks->register($token, true);

        return $token;
    }

    public function reuse(#[SensitiveParameter] string $raw): string
    {
        if (preg_match(self::TOKEN, $raw) !== 1) {
            throw new InvalidArgumentException('Invalid form token.');
        }
        $this->masks->register($raw, true);

        return $raw;
    }

    /**
     * @param  'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner'  $form
     * @return array{token: string, tag: string, ttl: int}|null
     */
    public function check(string $form, #[SensitiveParameter] mixed $masked): ?array
    {
        self::form($form);
        $raw = MaskedTokens::unmask($masked);
        if ($raw === null || preg_match(self::TOKEN, $raw) !== 1) {
            return null;
        }
        $bytes = MaskedTokens::decode($raw, self::BYTES);
        if ($bytes === null) {
            return null;
        }
        $nonce = mb_substr($bytes, 0, self::NONCE_BYTES, '8bit');
        $expiry = mb_substr($bytes, self::NONCE_BYTES, 4, '8bit');
        $mac = mb_substr($bytes, self::NONCE_BYTES + 4, null, '8bit');
        $unpacked = unpack('N', $expiry);
        $at = is_array($unpacked) && is_int($unpacked[1] ?? null) ? $unpacked[1] : 0;
        $now = CarbonImmutable::now()->getTimestamp();
        if ($at <= $now || $at > $now + self::TTL + self::SKEW) {
            return null;
        }
        $day = Purpose::WebSession->epochAt($at - self::TTL);
        try {
            $key = $this->subkey($day, 'form');
            $tagKey = $this->subkey($day, 'form-replay');
        } catch (KeydUnavailable) {
            return null;
        }
        if ($key === null || $tagKey === null || ! hash_equals(mb_substr(hash_hmac('sha256', $this->message($form, $nonce, $expiry), $key, true), 0, self::MAC_BYTES, '8bit'), $mac)) {
            return null;
        }

        return ['token' => $raw, 'tag' => hash_hmac('sha256', $nonce, $tagKey), 'ttl' => max(1, $at - $now)];
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    public function claim(string $form, #[SensitiveParameter] mixed $masked): FormClaim
    {
        $checked = $this->check($form, $masked);
        if ($checked === null) {
            $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $form, 'result' => 'invalid']);

            return FormClaim::invalid($form);
        }
        $connection = $this->redis->connection();
        $key = self::replayKey($checked['tag']);
        $prefix = self::resultPrefix($form).':';
        for ($round = 0; ; $round++) {
            $set = $connection->command('set', [$key, 'pending', 'EX', self::PENDING_TTL, 'NX']);
            if ($set !== null && $set !== false) {
                $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $form, 'result' => 'acquired']);

                return FormClaim::acquired($form, $checked['tag'], $checked['token'], $checked['ttl']);
            }
            $value = $connection->command('get', [$key]);
            if (is_string($value) && preg_match(self::RESULT, $value) === 1 && str_starts_with($value, $prefix)) {
                $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $form, 'result' => 'duplicate']);

                return FormClaim::done($form, $checked['tag'], $checked['token'], mb_substr($value, mb_strlen($prefix)), $checked['ttl']);
            }
            if ($value !== null && $value !== 'pending') {
                $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $form, 'result' => 'invalid']);

                return FormClaim::invalid($form);
            }
            if ($round >= self::WAIT_ROUNDS) {
                $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $form, 'result' => 'pending']);

                return FormClaim::pending($form, $checked['tag'], $checked['token'], $checked['ttl']);
            }
            if ($value === 'pending') {
                Sleep::for(self::WAIT_MS)->milliseconds();
            }
        }
    }

    public function complete(FormClaim $claim, string $id): void
    {
        if (! $claim->isAcquired() || $claim->hash === null) {
            throw new InvalidArgumentException('Only an acquired form claim can complete.');
        }
        $result = self::resultPrefix($claim->form).':'.$id;
        if (preg_match(self::RESULT, $result) !== 1) {
            throw new InvalidArgumentException('Invalid form result.');
        }
        $this->redis->connection()->command('set', [self::replayKey($claim->hash), $result, 'EX', $claim->ttl + self::SKEW]);
        $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $claim->form, 'result' => 'completed']);
    }

    public function replayOnce(FormClaim $claim): bool
    {
        if ($claim->status !== FormClaim::DONE || $claim->hash === null) {
            return false;
        }
        $set = $this->redis->connection()->command('set', [self::replayKey($claim->hash).':replayed', '1', 'EX', $claim->ttl + self::SKEW, 'NX']);
        $replayed = $set !== null && $set !== false;
        $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $claim->form, 'result' => $replayed ? 'replayed' : 'retired']);

        return $replayed;
    }

    public function release(FormClaim $claim, bool $keepToken): void
    {
        if ($claim->hash === null) {
            return;
        }
        $key = self::replayKey($claim->hash);
        if ($keepToken) {
            if ($claim->isAcquired()) {
                $this->redis->connection()->command('del', [$key]);
            }
        } else {
            $this->redis->connection()->command('set', [$key, self::VOID, 'EX', $claim->ttl + self::SKEW]);
        }
        $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $claim->form, 'result' => $keepToken ? 'reopened' : 'released']);
    }

    /** @param 'paste'|'comment'|'edit'|'collection'|'appeal'|'checkout'|'bio'|'banner' $form */
    public function discard(string $form, #[SensitiveParameter] mixed $masked): void
    {
        $checked = $this->check($form, $masked);
        if ($checked === null || ! $this->valkey->available()) {
            return;
        }
        try {
            $this->redis->connection()->command('set', [self::replayKey($checked['tag']), self::VOID, 'EX', $checked['ttl'] + self::SKEW, 'NX']);
        } catch (Throwable $exception) {
            $this->valkey->failed($exception);
        }
        $this->metrics->increment('doxland_web_form_tokens_total', ['form' => $form, 'result' => 'discarded']);
    }

    public static function idempotencyKey(#[SensitiveParameter] string $token): string
    {
        if (preg_match(self::TOKEN, $token) !== 1) {
            throw new InvalidArgumentException('Invalid form token.');
        }

        return mb_substr(MaskedTokens::base64url(hash_hmac('sha256', $token, Keys::derive('doxland-form-idem-v1'), true)), 0, 43, '8bit');
    }

    public static function orderIdempotencyKey(#[SensitiveParameter] string $token): string
    {
        if (preg_match(self::TOKEN, $token) !== 1) {
            throw new InvalidArgumentException('Invalid form token.');
        }

        return mb_substr(MaskedTokens::base64url(hash_hmac('sha256', $token, Keys::derive('doxland-pay-idem-v1'), true)), 0, 43, '8bit');
    }

    public static function resultPrefix(string $form): string
    {
        return match ($form) {
            'edit' => 'revision',
            'checkout' => 'order',
            default => $form,
        };
    }

    private function message(string $form, string $nonce, string $expiry): string
    {
        $user = $this->auth->guard()->id();

        return "form\0".$nonce.$expiry.$form."\0".(is_string($user) ? $user : '-');
    }

    private function subkey(int $day, string $label): ?string
    {
        $index = $day.':'.$label;
        if (! array_key_exists($index, $this->keys)) {
            $this->keys[$index] = $this->keyCache->purposeKey(Purpose::WebSession, $day)?->derive($label);
        }

        return $this->keys[$index];
    }

    private static function replayKey(string $tag): string
    {
        return 'form:'.$tag;
    }

    private static function form(string $form): void
    {
        if (! in_array($form, self::FORMS, true)) {
            throw new InvalidArgumentException('Unknown form.');
        }
    }
}
