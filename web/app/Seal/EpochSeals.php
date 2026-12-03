<?php

declare(strict_types=1);

namespace App\Seal;

use App\Keyd\KeyCache;
use LogicException;
use SensitiveParameter;

final readonly class EpochSeals
{
    private const VALUE = '/\A([0-9]{1,10})\.([A-Za-z0-9_-]{63,})\z/';

    public function __construct(private KeyCache $keys) {}

    public function seal(Purpose $purpose, string $row, #[SensitiveParameter] string $data): string
    {
        $keyPurpose = $purpose->epochKey() ?? throw new LogicException('Not an epoch purpose.');
        $key = $this->keys->requirePurposeKey($keyPurpose, $this->keys->currentEpoch($keyPurpose));

        return $key->version.'.'.self::base64url(Sealer::seal($purpose, $key->bytes(), $row, $key->version, $data));
    }

    public function open(Purpose $purpose, string $row, mixed $value): ?string
    {
        $keyPurpose = $purpose->epochKey() ?? throw new LogicException('Not an epoch purpose.');
        if (! is_string($value) || mb_strlen($value, '8bit') > 2 * $purpose->maxBytes() + 256 || preg_match(self::VALUE, $value, $match) !== 1) {
            return null;
        }
        $epoch = (int) $match[1];
        $current = $this->keys->currentEpoch($keyPurpose);
        if ($epoch !== $current && $epoch !== $current - 1) {
            return null;
        }
        $key = $this->keys->purposeKey($keyPurpose, $epoch);
        $sealed = base64_decode(strtr($match[2], '-_', '+/'), true);
        if ($key === null || ! is_string($sealed)) {
            return null;
        }
        try {
            return Sealer::open($purpose, $key->bytes(), $row, $epoch, $sealed);
        } catch (SealFailure) {
            return null;
        }
    }

    public static function base64url(string $bytes): string
    {
        return rtrim(strtr(base64_encode($bytes), '+/', '-_'), '=');
    }
}
