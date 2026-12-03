<?php

declare(strict_types=1);

namespace App\View\Panel;

final class Badges
{
    public const ALL = [
        'first_paste',
        'ten_pastes',
        'views_100',
        'views_1000',
        'well_liked',
        'ascii_artist',
        'conversation',
        'helpful',
        'weekly_best',
        'contest_entrant',
        'contest_podium',
        'contest_winner',
        'paste_of_the_day',
    ];

    public static function known(mixed $code): ?string
    {
        return is_string($code) && in_array($code, self::ALL, true) ? $code : null;
    }
}
