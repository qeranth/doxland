<?php

declare(strict_types=1);

namespace App\View;

final class NameStyles
{
    public const RICH_COLOURS = ['ember', 'amber', 'mint', 'sky', 'iris', 'rose'];

    public const ELITE_COLOURS = ['lemon', 'lime', 'cobalt', 'orchid', 'sand', 'frost'];

    public const COLOURS = [...self::RICH_COLOURS, ...self::ELITE_COLOURS];

    public const TWO_TONES = [
        'dawn' => ['ember', 'rose'],
        'lagoon' => ['sky', 'mint'],
        'nebula' => ['iris', 'orchid'],
        'aurora' => ['lime', 'sky'],
    ];

    public const EFFECTS = ['none', 'glow', 'shimmer', 'sparkle', 'glitch'];

    public const RICH_EFFECTS = ['none', 'glow'];

    public const ANIMATED = ['shimmer', 'sparkle', 'glitch'];

    public const RANKS = ['rich', 'elite'];

    /** @return list<string> */
    public static function colours(?string $rank): array
    {
        return match ($rank) {
            'rich' => self::RICH_COLOURS,
            'elite' => [...self::COLOURS, ...array_keys(self::TWO_TONES)],
            default => [],
        };
    }

    /** @return list<string> */
    public static function effects(?string $rank): array
    {
        return match ($rank) {
            'rich' => self::RICH_EFFECTS,
            'elite' => self::EFFECTS,
            default => [],
        };
    }

    public static function allowed(?string $rank, ?string $colour, string $effect): bool
    {
        if (! in_array($rank, self::RANKS, true)) {
            return false;
        }

        return ($colour === null || in_array($colour, self::colours($rank), true)) && in_array($effect, self::effects($rank), true);
    }

    public static function twoTone(string $colour): bool
    {
        return array_key_exists($colour, self::TWO_TONES);
    }

    public static function animated(string $effect): bool
    {
        return in_array($effect, self::ANIMATED, true);
    }
}
