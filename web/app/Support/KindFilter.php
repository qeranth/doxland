<?php

declare(strict_types=1);

namespace App\Support;

use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Kind;
use App\Core\Data\PasteMeta;
use Closure;

final class KindFilter
{
    public const ALL = 'all';

    /**
     * @param  Closure(Kind|null): string  $url
     * @return list<array{kind: string, url: string, current: bool}>
     */
    public static function links(?Kind $current, Closure $url): array
    {
        $links = [['kind' => self::ALL, 'url' => $url(null), 'current' => $current === null]];
        foreach (Kind::cases() as $kind) {
            $links[] = ['kind' => $kind->value, 'url' => $url($kind), 'current' => $kind === $current];
        }

        return $links;
    }

    /** @param list<PasteMeta> $pastes */
    public static function check(?Kind $kind, array $pastes): void
    {
        if ($kind === null) {
            return;
        }
        foreach ($pastes as $paste) {
            if ($paste->kind !== $kind) {
                throw CoreUnavailable::malformed('kind');
            }
        }
    }
}
