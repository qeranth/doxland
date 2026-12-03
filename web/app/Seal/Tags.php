<?php

declare(strict_types=1);

namespace App\Seal;

use App\Core\IpAddress;
use App\Keyd\KeyCache;
use App\Keyd\Purpose as KeyPurpose;
use InvalidArgumentException;
use SensitiveParameter;

final class Tags
{
    public const ACCOUNT_LABEL = 'doxland-account-v1 ';

    public const DUMMY_USER = '00000000-0000-0000-0000-000000000000';

    private const UUID = '/\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z/';

    /** @var array<string, string|null> */
    private array $subkeys = [];

    public function __construct(private readonly KeyCache $keys) {}

    public static function accountLabel(string $name): string
    {
        return self::ACCOUNT_LABEL.$name."\0";
    }

    public function verifier(string $userId, #[SensitiveParameter] string $authKey): string
    {
        if (mb_strlen($authKey, '8bit') !== 32) {
            throw new InvalidArgumentException('An account key has 32 bytes.');
        }

        return hash_hmac('sha256', self::accountLabel('verifier').self::uuidBytes($userId).$authKey, $this->loginKey('verifier'), true);
    }

    public function recoveryCode(string $userId, #[SensitiveParameter] string $normalised): string
    {
        return hash_hmac('sha256', self::uuidBytes($userId).$normalised, $this->loginKey('recovery'), true);
    }

    public function username(#[SensitiveParameter] string $typed): string
    {
        return mb_substr(hash_hmac('sha256', mb_strtolower($typed, 'UTF-8'), $this->loginKey('username'), true), 0, 16, '8bit');
    }

    public function throttleKey(string $bucket, #[SensitiveParameter] string $subject): string
    {
        return hash_hmac('sha256', $bucket."\0".$subject, $this->loginKey('throttle'));
    }

    public function sessionTag(string $sessionId): string
    {
        return rtrim(strtr(base64_encode(hash_hmac('sha256', "doxland-session-tag-v1\0".self::uuidBytes($sessionId), $this->loginKey('session_tag'), true)), '+/', '-_'), '=');
    }

    public function ip(string $ip, ?int $day = null): string
    {
        $key = $day === null
            ? $this->keys->requirePurposeKey(KeyPurpose::Ip, $this->keys->currentEpoch(KeyPurpose::Ip))
            : $this->keys->requirePurposeKey(KeyPurpose::Ip, $day);

        return mb_substr(hash_hmac('sha256', "doxland-ip-v1\0".IpAddress::subject($ip), $key->bytes(), true), 0, 16, '8bit');
    }

    public function ipHex(string $ip): string
    {
        return bin2hex($this->ip($ip));
    }

    public static function uuidBytes(string $uuid): string
    {
        if (preg_match(self::UUID, $uuid) !== 1) {
            throw new InvalidArgumentException('Invalid uuid.');
        }

        return (string) hex2bin(str_replace('-', '', $uuid));
    }

    private function loginKey(string $label): string
    {
        $key = $this->subkeys[$label] ?? $this->keys->requirePurposeKey(KeyPurpose::WebLogin)->derive($label);
        $this->subkeys[$label] = $key;

        return $key;
    }

    public function __destruct()
    {
        foreach ($this->subkeys as $label => $key) {
            unset($this->subkeys[$label]);
            if ($key !== null) {
                sodium_memzero($key);
            }
        }
    }

    /** @return array<string, string> */
    public function __debugInfo(): array
    {
        return ['subkeys' => '<redacted>'];
    }
}
