<?php

declare(strict_types=1);

namespace App\View;

use App\Core\Data\PhotoSet;
use App\Core\Data\PhotoView;

final class Photos
{
    public const SRCSET = ['thumb', 'medium', 'display'];

    public const SHOWN = 9;

    public const SHORT_PASTE_LINES = 30;

    /**
     * @return list<array{att: string, position: int, w: int, h: int, alt: string, state: string, src: array<string, string>, set: list<array{name: string, width: int, height: int, url: string}>, protected: bool}>
     */
    public static function items(mixed $photos, string $pasteId): array
    {
        if (! is_iterable($photos)) {
            return [];
        }
        $out = [];
        foreach ($photos as $photo) {
            if (! $photo instanceof PhotoView || count($out) >= PhotoSet::MAX) {
                continue;
            }
            $out[] = [
                'att' => $photo->att,
                'position' => $photo->position,
                'w' => max(0, $photo->width ?? 0),
                'h' => max(0, $photo->height ?? 0),
                'alt' => $photo->alt,
                'state' => $photo->state,
                'src' => $photo->world === PhotoSet::PUBLIC ? $photo->sources($pasteId) : [],
                'set' => $photo->world === PhotoSet::PUBLIC ? $photo->srcset($pasteId) : [],
                'protected' => $photo->world === PhotoSet::E2E,
            ];
        }

        return $out;
    }

    public static function countClass(int $count): string
    {
        return 'ph-n'.max(1, $count);
    }

    public static function aspect(int $width, int $height): ?string
    {
        if ($width <= 0 || $height <= 0) {
            return null;
        }

        return sprintf('%.4F', min(2.0, max(0.8, $width / $height)));
    }

    /** @param list<array{name: string, width: int, height: int, url: string}> $set */
    public static function srcset(array $set): string
    {
        $parts = [];
        $widths = [];
        foreach ($set as $variant) {
            if (! in_array($variant['name'], self::SRCSET, true) || $variant['width'] <= 0 || in_array($variant['width'], $widths, true)) {
                continue;
            }
            $widths[] = $variant['width'];
            $parts[] = $variant['url'].' '.$variant['width'].'w';
        }

        return implode(', ', $parts);
    }

    /** @param array<string, string> $src */
    public static function fallback(array $src): ?string
    {
        return $src['medium'] ?? $src['display'] ?? $src['thumb'] ?? $src['full'] ?? null;
    }

    public static function sizes(int $count, int $index): string
    {
        return match (true) {
            $count <= 1 => '(min-width: 900px) 80ch, calc(100vw - 32px)',
            $count === 3 && $index === 0 => '(min-width: 900px) 480px, calc(66vw - 24px)',
            $count === 2, $count === 4, $count === 5 && $index < 2 => '(min-width: 900px) 360px, calc(50vw - 20px)',
            default => '(min-width: 900px) 240px, calc(33vw - 16px)',
        };
    }

    public static function firstRow(int $count): int
    {
        return match (true) {
            $count <= 1 => 1,
            $count <= 5 => 2,
            default => 3,
        };
    }
}
