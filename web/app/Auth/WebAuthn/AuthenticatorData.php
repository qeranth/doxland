<?php

declare(strict_types=1);

namespace App\Auth\WebAuthn;

final readonly class AuthenticatorData
{
    public const UP = 0x01;

    public const UV = 0x04;

    public const BE = 0x08;

    public const BS = 0x10;

    public const AT = 0x40;

    public const ED = 0x80;

    public const MIN_LENGTH = 37;

    public const MAX_LENGTH = 16_384;

    private function __construct(
        public string $rpIdHash,
        public int $flags,
        public int $signCount,
        public ?string $credentialId,
        public ?CoseKey $key,
    ) {}

    public static function parse(string $data, bool $attested): self
    {
        $length = mb_strlen($data, '8bit');
        if ($length < self::MIN_LENGTH || $length > self::MAX_LENGTH) {
            throw new PasskeyFailure('authdata_size');
        }
        $flags = ord($data[32]);
        if (($flags & self::UP) === 0) {
            throw new PasskeyFailure('user_present');
        }
        if (($flags & self::UV) === 0) {
            throw new PasskeyFailure('user_verified');
        }
        if (($flags & self::BS) !== 0 && ($flags & self::BE) === 0) {
            throw new PasskeyFailure('backup_state');
        }
        if ((($flags & self::AT) !== 0) !== $attested) {
            throw new PasskeyFailure('attested_flag');
        }
        $count = unpack('N', mb_substr($data, 33, 4, '8bit'));
        $signCount = is_array($count) && is_int($count[1] ?? null) ? $count[1] : throw new PasskeyFailure('authdata_size');
        $offset = self::MIN_LENGTH;
        $credentialId = null;
        $key = null;
        if ($attested) {
            if ($length < $offset + 18) {
                throw new PasskeyFailure('authdata_size');
            }
            $idLength = (ord($data[$offset + 16]) << 8) | ord($data[$offset + 17]);
            $offset += 18;
            if ($idLength < 16 || $idLength > 1023 || $length < $offset + $idLength + 1) {
                throw new PasskeyFailure('credential_id');
            }
            $credentialId = mb_substr($data, $offset, $idLength, '8bit');
            $offset += $idLength;
            [$cose, $offset] = Cbor::decodePrefix($data, $offset);
            $key = CoseKey::fromCbor($cose);
        }
        if (($flags & self::ED) !== 0) {
            if ($offset >= $length) {
                throw new PasskeyFailure('extensions');
            }
            [$extensions, $offset] = Cbor::decodePrefix($data, $offset);
            if (! $extensions instanceof CborMap) {
                throw new PasskeyFailure('extensions');
            }
        }
        if ($offset !== $length) {
            throw new PasskeyFailure('authdata_trailing');
        }

        return new self(mb_substr($data, 0, 32, '8bit'), $flags, $signCount, $credentialId, $key);
    }

    public function backupEligible(): bool
    {
        return ($this->flags & self::BE) !== 0;
    }

    public function backupState(): bool
    {
        return ($this->flags & self::BS) !== 0;
    }
}
