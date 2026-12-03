<?php

declare(strict_types=1);

namespace App\View;

use App\Support\Prefs\Themes;

final class Theme
{
    public const ALL = Themes::ALL;

    public const BACKGROUNDS = [
        'classic' => '#000000',
        'green' => '#020c05',
        'amber' => '#0c0700',
        'ice' => '#00080d',
        'white' => '#050505',
    ];

    public static function background(string $theme): string
    {
        return self::BACKGROUNDS[$theme] ?? self::BACKGROUNDS['classic'];
    }
}
