<?php

declare(strict_types=1);

namespace App\Core\Data\Intel;

final class Markers
{
    public const ANY = '/[\x{0}-\x{8}\x{B}\x{C}\x{D}\x{E}-\x{1F}\x{7F}-\x{9F}\x{AD}\x{34F}\x{61C}\x{115F}\x{1160}\x{17B4}\x{17B5}\x{180B}-\x{180F}\x{200B}-\x{200F}\x{2028}-\x{202E}\x{2060}-\x{2064}\x{2066}-\x{206F}\x{3164}\x{FE00}-\x{FE0F}\x{FEFF}\x{FFA0}\x{FFF9}-\x{FFFB}\x{1D173}-\x{1D17A}\x{E0000}-\x{E007F}\x{E0100}-\x{E01EF}]/u';

    public const PROSE = '/[\x{0}-\x{8}\x{B}\x{C}\x{D}\x{E}-\x{1F}\x{7F}-\x{9F}\x{AD}\x{34F}\x{61C}\x{115F}\x{1160}\x{17B4}\x{17B5}\x{180B}-\x{180F}\x{200B}\x{200E}\x{200F}\x{2028}-\x{202E}\x{2060}-\x{2064}\x{2066}-\x{206F}\x{3164}\x{FE00}-\x{FE0D}\x{FEFF}\x{FFA0}\x{FFF9}-\x{FFFB}\x{1D173}-\x{1D17A}\x{E0000}-\x{E007F}\x{E0100}-\x{E01EF}]/u';

    private const HEX = '/\A[0-9A-F]{4,6}\z/';

    public static function hidden(string $text, bool $prose): bool
    {
        return preg_match($prose ? self::PROSE : self::ANY, $text) !== 0;
    }

    public static function codePoint(string $hex): ?int
    {
        if (preg_match(self::HEX, $hex) !== 1) {
            return null;
        }
        $point = (int) hexdec($hex);
        if (sprintf('%04X', $point) !== $hex || $point === 0) {
            return null;
        }
        $char = mb_chr($point, 'UTF-8');

        return is_string($char) && preg_match(self::ANY, $char) === 1 ? $point : null;
    }

    public static function char(string $hex): ?string
    {
        $point = self::codePoint($hex);
        if ($point === null) {
            return null;
        }
        $char = mb_chr($point, 'UTF-8');

        return is_string($char) ? $char : null;
    }
}
