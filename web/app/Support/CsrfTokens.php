<?php

declare(strict_types=1);

namespace App\Support;

use App\Keyd\KeyCache;
use App\Keyd\KeydUnavailable;
use App\Keyd\Purpose;
use Carbon\CarbonImmutable;
use InvalidArgumentException;
use SensitiveParameter;

final class CsrfTokens
{
    public const TTL = 86400;

    public const SKEW = 60;

    public const BYTES = 56;

    public const CLIENT = 'client';

    public const FORM = '/\A[a-z0-9_.]{1,64}\z/';

    /** @var array<int, string|null> */
    private array $keys = [];

    public function __construct(
        private readonly KeyCache $keyCache,
        private readonly Metrics $metrics,
    ) {}

    public function issue(string $form): string
    {
        self::form($form);
        $now = CarbonImmutable::now()->getTimestamp();
        $nonce = random_bytes(16);
        $expiry = pack('J', $now + self::TTL);
        $key = $this->key(Purpose::WebSession->epochAt($now)) ?? throw KeydUnavailable::of('failed');

        return MaskedTokens::base64url($nonce.$expiry.hash_hmac('sha256', 'csrf'.$nonce.$expiry.$form, $key, true));
    }

    public function valid(#[SensitiveParameter] string $raw, string $form): bool
    {
        if (preg_match(self::FORM, $form) !== 1) {
            return false;
        }
        $bytes = MaskedTokens::decode($raw, self::BYTES);
        if ($bytes === null) {
            return $this->refused('malformed');
        }
        $nonce = mb_substr($bytes, 0, 16, '8bit');
        $expiry = mb_substr($bytes, 16, 8, '8bit');
        $mac = mb_substr($bytes, 24, null, '8bit');
        $unpacked = unpack('J', $expiry);
        $at = is_array($unpacked) && is_int($unpacked[1] ?? null) ? $unpacked[1] : 0;
        $now = CarbonImmutable::now()->getTimestamp();
        if ($at <= $now || $at > $now + self::TTL + self::SKEW) {
            return $this->refused('expired');
        }
        try {
            $key = $this->key(Purpose::WebSession->epochAt($at - self::TTL));
        } catch (KeydUnavailable) {
            return $this->refused('keys');
        }
        if ($key === null || ! hash_equals(hash_hmac('sha256', 'csrf'.$nonce.$expiry.$form, $key, true), $mac)) {
            return $this->refused('mac');
        }

        return true;
    }

    public static function form(string $form): void
    {
        if (preg_match(self::FORM, $form) !== 1) {
            throw new InvalidArgumentException('Invalid form name.');
        }
    }

    private function key(int $day): ?string
    {
        if (! array_key_exists($day, $this->keys)) {
            $this->keys[$day] = $this->keyCache->purposeKey(Purpose::WebSession, $day)?->derive('csrf');
        }

        return $this->keys[$day];
    }

    private function refused(string $reason): bool
    {
        $this->metrics->increment('doxland_web_csrf_stateless_total', ['result' => $reason]);

        return false;
    }
}
