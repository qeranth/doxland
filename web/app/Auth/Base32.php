<?php

declare(strict_types=1);

namespace App\Auth;

final class Base32
{
    private const ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ234567';

    public static function encode(string $bytes): string
    {
        $out = '';
        $buffer = 0;
        $bits = 0;
        $length = mb_strlen($bytes, '8bit');
        for ($i = 0; $i < $length; $i++) {
            $buffer = ($buffer << 8) | ord($bytes[$i]);
            $bits += 8;
            while ($bits >= 5) {
                $bits -= 5;
                $out .= self::ALPHABET[($buffer >> $bits) & 31];
            }
            $buffer &= (1 << $bits) - 1;
        }
        if ($bits > 0) {
            $out .= self::ALPHABET[($buffer << (5 - $bits)) & 31];
        }

        return $out;
    }

    public static function decode(string $text): ?string
    {
        if ($text === '' || preg_match('/\A[A-Z2-7]+\z/', $text) !== 1) {
            return null;
        }
        $out = '';
        $buffer = 0;
        $bits = 0;
        $length = mb_strlen($text, '8bit');
        for ($i = 0; $i < $length; $i++) {
            $buffer = ($buffer << 5) | (int) mb_strpos(self::ALPHABET, $text[$i]);
            $bits += 5;
            if ($bits >= 8) {
                $bits -= 8;
                $out .= chr(($buffer >> $bits) & 0xFF);
            }
            $buffer &= (1 << $bits) - 1;
        }
        if ($buffer !== 0) {
            return null;
        }

        return $out;
    }
}
