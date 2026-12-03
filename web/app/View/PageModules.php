<?php

declare(strict_types=1);

namespace App\View;

use InvalidArgumentException;

final class PageModules
{
    public const MAX = 3;

    public const NAMES = ['paste-new', 'paste-view', 'account', 'messages', 'crew', 'live', 'verify', 'order', 'inbox', 'friends', 'groups'];

    public const ENTRY = 'resources/ts/pages/%s.ts';

    /** @return list<string> */
    public static function parse(string $declared): array
    {
        $declared = trim(html_entity_decode($declared, ENT_QUOTES | ENT_HTML5, 'UTF-8'));
        if ($declared === '') {
            return [];
        }
        $names = array_map('trim', explode(',', $declared));
        if (count($names) > self::MAX || count(array_unique($names)) !== count($names)) {
            throw new InvalidArgumentException('page modules: at most '.self::MAX.' distinct names');
        }
        foreach ($names as $name) {
            if (! in_array($name, self::NAMES, true)) {
                throw new InvalidArgumentException('page modules: unknown name');
            }
        }

        return $names;
    }

    /**
     * @param  list<string>  $names
     * @return list<string>
     */
    public static function entries(array $names): array
    {
        return array_map(static fn (string $name): string => sprintf(self::ENTRY, $name), $names);
    }
}
