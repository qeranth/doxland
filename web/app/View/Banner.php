<?php

declare(strict_types=1);

namespace App\View;

use Illuminate\Support\HtmlString;
use InvalidArgumentException;

final class Banner
{
    public const LARGE_MAX_COLUMNS = 76;

    public const SMALL_MAX_COLUMNS = 35;

    public const MINI_MAX_COLUMNS = 25;

    public const WORD = 'DOXLAND';

    private const LARGE = [
        'D' => [
            ' _______  ',
            '|   __  \\ ',
            '|  |  |  |',
            '|  |  |  |',
            '|  |__|  |',
            '|_______/ ',
        ],
        'O' => [
            '  ______  ',
            ' /  __  \\ ',
            '|  |  |  |',
            '|  |  |  |',
            '|  |__|  |',
            ' \\______/ ',
        ],
        'X' => [
            '___    ___',
            '\\  \\  /  /',
            ' \\  \\/  / ',
            '  >    <  ',
            ' /  /\\  \\ ',
            '/__/  \\__\\',
        ],
        'L' => [
            ' __      ',
            '|  |     ',
            '|  |     ',
            '|  |     ',
            '|  |____ ',
            '|_______|',
        ],
        'A' => [
            '  ______  ',
            ' /  __  \\ ',
            '|  |__|  |',
            '|   __   |',
            '|  |  |  |',
            '|__|  |__|',
        ],
        'N' => [
            ' ___   __ ',
            '|   \\ |  |',
            '|    \\|  |',
            '|  |\\    |',
            '|  | \\   |',
            '|__|  \\__|',
        ],
    ];

    private const SMALL = [
        'D' => [' __ ', '|  \\', '|  |', '|__/'],
        'O' => [' __ ', '/  \\', '|  |', '\\__/'],
        'X' => ['    ', '\\  /', ' >< ', '/  \\'],
        'L' => ['    ', '|   ', '|   ', '|___'],
        'A' => [' __ ', '/  \\', '|__|', '|  |'],
        'N' => ['     ', '|\\  |', '| \\ |', '|  \\|'],
    ];

    private const MINI = [
        'D' => [' _ ', '| \\', '|_/'],
        'O' => [' _ ', '/ \\', '\\_/'],
        'X' => ['  ', '\\/', '/\\'],
        'L' => ['  ', '| ', '|_'],
        'A' => [' _ ', '|_|', '| |'],
        'N' => ['   ', '|\\|', '| |'],
    ];

    /** @var array<string, string> */
    private static array $rendered = [];

    public static function large(): HtmlString
    {
        return new HtmlString(CodeTable::escape(self::art('large')));
    }

    public static function small(): HtmlString
    {
        return new HtmlString(CodeTable::escape(self::art('small')));
    }

    public static function mini(): HtmlString
    {
        return new HtmlString(CodeTable::escape(self::art('mini')));
    }

    public static function art(string $size): string
    {
        if (isset(self::$rendered[$size])) {
            return self::$rendered[$size];
        }
        [$glyphs, $limit] = match ($size) {
            'large' => [self::LARGE, self::LARGE_MAX_COLUMNS],
            'small' => [self::SMALL, self::SMALL_MAX_COLUMNS],
            'mini' => [self::MINI, self::MINI_MAX_COLUMNS],
            default => throw new InvalidArgumentException('unknown banner size'),
        };

        return self::$rendered[$size] = self::compose($glyphs, self::WORD, 1, $limit);
    }

    /** @param array<string, list<string>> $glyphs */
    public static function compose(array $glyphs, string $word, int $gap, int $limit): string
    {
        if ($word === '' || preg_match('/\A[A-Z]{1,16}\z/', $word) !== 1) {
            throw new InvalidArgumentException('banner word must be 1 to 16 capital letters');
        }
        if ($gap < 0 || $gap > 4) {
            throw new InvalidArgumentException('banner gap out of range');
        }
        $height = null;
        $parts = [];
        foreach (mb_str_split($word) as $letter) {
            $glyph = $glyphs[$letter] ?? throw new InvalidArgumentException('no glyph for '.$letter);
            self::assertGlyph($glyph);
            $height ??= count($glyph);
            if (count($glyph) !== $height) {
                throw new InvalidArgumentException('glyph '.$letter.' has a different height');
            }
            $parts[] = $glyph;
        }
        $rows = [];
        for ($row = 0; $row < (int) $height; $row++) {
            $cells = [];
            foreach ($parts as $glyph) {
                $cells[] = $glyph[$row] ?? '';
            }
            $rows[] = rtrim(implode(str_repeat(' ', $gap), $cells));
        }
        $art = implode("\n", $rows);
        if (self::columns($art) > $limit) {
            throw new InvalidArgumentException('banner wider than '.$limit.' columns');
        }

        return $art;
    }

    public static function columns(string $art): int
    {
        $widest = 0;
        foreach (explode("\n", $art) as $line) {
            $widest = max($widest, mb_strlen($line, 'UTF-8'));
        }

        return $widest;
    }

    /** @param list<string> $glyph */
    private static function assertGlyph(array $glyph): void
    {
        if ($glyph === []) {
            throw new InvalidArgumentException('empty glyph');
        }
        $width = null;
        foreach ($glyph as $line) {
            if (preg_match('/\A[ _|\/\\\\<>]*\z/', $line) !== 1) {
                throw new InvalidArgumentException('glyph contains a character outside the banner set');
            }
            $length = mb_strlen($line, 'UTF-8');
            $width ??= $length;
            if ($length !== $width) {
                throw new InvalidArgumentException('glyph rows differ in width');
            }
        }
    }
}
