<?php

declare(strict_types=1);

namespace App\Seal;

use SensitiveParameter;
use SodiumException;

final class Sealer
{
    public const MAGIC = 'DXS1';

    public const VERSION = "\x01";

    public const HEADER = 31;

    public const TAG = 16;

    public const NONCE = 24;

    public const SALT = 'doxland-seal-v1';

    public static function seal(Purpose $purpose, #[SensitiveParameter] string $key, string $row, int $version, #[SensitiveParameter] string $data): string
    {
        return self::sealAs(Layout::of($purpose), $key, $row, $version, $data, random_bytes(self::NONCE));
    }

    public static function open(Purpose $purpose, #[SensitiveParameter] string $key, string $row, int $version, string $sealed): string
    {
        return self::openAs(Layout::of($purpose), $key, $row, $version, $sealed);
    }

    public static function sealAs(Layout $layout, #[SensitiveParameter] string $key, string $row, int $version, #[SensitiveParameter] string $data, string $nonce): string
    {
        $length = mb_strlen($data, '8bit');
        if ($length > $layout->maxBytes || ($layout->text && ! mb_check_encoding($data, 'UTF-8'))
            || mb_strlen($nonce, '8bit') !== self::NONCE || $nonce === str_repeat("\0", self::NONCE)) {
            throw SealFailure::refused();
        }
        $header = self::MAGIC.self::VERSION.pack('n', $layout->id).$nonce;
        $record = pack('N', $length).$data;
        $record .= str_repeat("\0", self::recordLength($layout->padded, $length) - mb_strlen($record, '8bit'));
        $subkey = self::purposeKey($layout, $key);
        $sealed = sodium_crypto_aead_xchacha20poly1305_ietf_encrypt($record, self::aad($header, $layout, $row, $version), $nonce, $subkey);
        sodium_memzero($subkey);
        sodium_memzero($record);

        return $header.$sealed;
    }

    public static function openAs(Layout $layout, #[SensitiveParameter] string $key, string $row, int $version, string $sealed): string
    {
        $total = mb_strlen($sealed, '8bit');
        if ($total < self::HEADER + 4 + self::TAG || $total > self::HEADER + self::recordLength($layout->padded, $layout->maxBytes) + self::TAG
            || mb_substr($sealed, 0, 5, '8bit') !== self::MAGIC.self::VERSION) {
            throw SealFailure::invalid();
        }
        $unpacked = unpack('n', $sealed, 5);
        if (! is_array($unpacked) || ($unpacked[1] ?? null) !== $layout->id) {
            throw SealFailure::invalid();
        }
        $header = mb_substr($sealed, 0, self::HEADER, '8bit');
        $nonce = mb_substr($sealed, 7, self::NONCE, '8bit');
        if ($nonce === str_repeat("\0", self::NONCE)) {
            throw SealFailure::invalid();
        }
        $subkey = self::purposeKey($layout, $key);
        try {
            $record = sodium_crypto_aead_xchacha20poly1305_ietf_decrypt(
                mb_substr($sealed, self::HEADER, null, '8bit'),
                self::aad($header, $layout, $row, $version),
                $nonce,
                $subkey,
            );
        } catch (SodiumException) {
            $record = false;
        }
        sodium_memzero($subkey);
        if (! is_string($record)) {
            throw SealFailure::invalid();
        }

        return self::unpad($layout, $record);
    }

    public static function recordLength(bool $padded, int $dataBytes): int
    {
        return $padded ? self::padme(max($dataBytes + 4, 64)) : $dataBytes + 4;
    }

    public static function padme(int $length): int
    {
        if ($length < 2) {
            return $length;
        }
        $exponent = 0;
        while (($length >> ($exponent + 1)) > 0) {
            $exponent++;
        }
        $bits = 0;
        for ($value = $exponent; $value > 0; $value >>= 1) {
            $bits++;
        }
        $mask = (1 << ($exponent - $bits)) - 1;

        return ($length + $mask) & ~$mask;
    }

    public static function aad(string $header, Layout $layout, string $row, int $version): string
    {
        $rowLength = mb_strlen($row, '8bit');
        if ($rowLength < 1 || $rowLength > 255 || $version < 0 || $version > 0xFFFFFFFF) {
            throw SealFailure::refused();
        }

        return $header.chr(mb_strlen($layout->table, '8bit')).$layout->table.chr(mb_strlen($layout->column, '8bit')).$layout->column.chr($rowLength).$row.pack('N', $version);
    }

    public static function purposeKey(Layout $layout, #[SensitiveParameter] string $key): string
    {
        if (mb_strlen($key, '8bit') !== 32 || $key === str_repeat("\0", 32)) {
            throw SealFailure::refused();
        }

        return hash_hkdf('sha256', $key, 32, self::SALT.' '.$layout->label."\0", self::SALT);
    }

    private static function unpad(Layout $layout, #[SensitiveParameter] string $record): string
    {
        $recordLength = mb_strlen($record, '8bit');
        $unpacked = unpack('N', $record);
        $length = is_array($unpacked) ? ($unpacked[1] ?? null) : null;
        if (! is_int($length) || $length > $recordLength - 4 || $length > $layout->maxBytes
            || self::recordLength($layout->padded, $length) !== $recordLength) {
            sodium_memzero($record);

            throw SealFailure::invalid();
        }
        $padding = mb_substr($record, 4 + $length, null, '8bit');
        $data = mb_substr($record, 4, $length, '8bit');
        sodium_memzero($record);
        if ($padding !== str_repeat("\0", mb_strlen($padding, '8bit')) || ($layout->text && ! mb_check_encoding($data, 'UTF-8'))) {
            throw SealFailure::invalid();
        }

        return $data;
    }
}
