<?php

declare(strict_types=1);

namespace App\View;

final class ErrorArt
{
    public const MAX_COLUMNS = 16;

    public const MAX_ROWS = 6;

    private const ARTS = [
        404 => [
            ' ______',
            '|      |\\',
            '|   ?  |_\\',
            '|         |',
            '|_________|',
        ],
        410 => [
            '    .--.',
            "  .'    '.",
            ' |   ||   |',
            ' |  ====  |',
            ' |   ||   |',
            '_|________|_',
        ],
        419 => [
            ' _______',
            ' \\     /',
            '  \\ . /',
            '  /:::\\',
            ' /:::::\\',
            " '-----'",
        ],
        429 => [
            ' .---.',
            ' | @ |',
            ' | o |',
            ' | o |',
            " '---'",
            '   |',
        ],
        500 => [
            '  \\ | /',
            ' _______',
            '|[]  :::|',
            '|-------|',
            '|[]  :::|',
            '|_______|',
        ],
        503 => [
            ' ____________',
            '|/// /// ///|',
            ' ||       ||',
            ' ||       ||',
            '_||_     _||_',
        ],
    ];

    private const FALLBACK = [
        '    /\\',
        '   /  \\',
        '  / !! \\',
        ' /______\\',
    ];

    public static function for(int $status): string
    {
        return implode("\n", self::ARTS[$status] ?? self::FALLBACK);
    }

    /** @return list<int> */
    public static function statuses(): array
    {
        return array_keys(self::ARTS);
    }
}
