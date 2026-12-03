<?php

declare(strict_types=1);

namespace App\View\Panel;

use App\View\Text;

final class ContestThemes
{
    public const ALL = [
        'rain', 'night_train', 'lighthouse', 'cat', 'robot', 'city', 'garden', 'space',
        'ocean', 'mountain', 'coffee', 'music', 'castle', 'forest', 'bicycle', 'map',
        'clock', 'bridge', 'snow', 'fire', 'owl', 'ship', 'desert', 'market',
        'keyboard', 'dragon', 'tree', 'window', 'moon', 'bird', 'tea', 'train_station',
        'island', 'book', 'storm', 'lantern', 'fish', 'rocket', 'village', 'cave',
        'harvest', 'kite', 'river', 'game', 'mask', 'friends', 'home', 'door',
    ];

    public static function name(string $theme): string
    {
        return in_array($theme, self::ALL, true) ? Text::get('community.contest.themes.'.$theme) : $theme;
    }
}
