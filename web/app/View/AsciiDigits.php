<?php

declare(strict_types=1);

namespace App\View;

final class AsciiDigits
{
    public const MAX_DIGITS = 6;

    public const ROWS = 5;

    private const GAP = '  ';

    private const GLYPHS = [
        '0' => [' ___ ', '|   |', '|   |', '|   |', '|___|'],
        '1' => ['     ', ' /|  ', '  |  ', '  |  ', ' _|_ '],
        '2' => [' ___ ', '    |', ' ___|', '|    ', '|___ '],
        '3' => [' ___ ', '    |', ' ___|', '    |', ' ___|'],
        '4' => ['     ', '|   |', '|___|', '    |', '    |'],
        '5' => [' ___ ', '|    ', '|___ ', '    |', ' ___|'],
        '6' => [' ___ ', '|    ', '|___ ', '|   |', '|___|'],
        '7' => [' ___ ', '    |', '    |', '    |', '    |'],
        '8' => [' ___ ', '|   |', '|___|', '|   |', '|___|'],
        '9' => [' ___ ', '|   |', '|___|', '    |', ' ___|'],
    ];

    public static function render(string $digits): string
    {
        $rows = array_fill(0, self::ROWS, '');
        $drawn = 0;
        $length = mb_strlen($digits, '8bit');
        for ($offset = 0; $offset < $length && $drawn < self::MAX_DIGITS; $offset++) {
            $glyph = self::GLYPHS[$digits[$offset]] ?? null;
            if ($glyph === null) {
                continue;
            }
            foreach ($glyph as $row => $part) {
                $rows[$row] .= ($drawn > 0 ? self::GAP : '').$part;
            }
            $drawn++;
        }

        return $drawn === 0 ? '' : implode("\n", array_map(rtrim(...), $rows));
    }
}
