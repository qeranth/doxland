<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\CoreUnavailable;
use App\Core\Data\PasteMeta;
use App\Core\Data\PhotoSet;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class PhotoGeometryTest extends TestCase
{
    use FakesCore;

    private const ID = 'Ab3dE5gH9jK1';

    private const SERVE = 'SSSSSSSSSSSSSSSSSSSSSS';

    private const BASE = 'http://127.0.0.1:21080/i/SSSSSSSSSSSSSSSSSSSSSS/';

    /**
     * @param  list<array<string, mixed>>  $sizes
     * @param  list<string>  $variants
     * @return array<string, mixed>
     */
    private static function item(array $sizes, array $variants, string $state = 'public'): array
    {
        return [
            'att' => str_repeat('a', 32), 'position' => 0, 'state' => $state, 'hold_reason' => $state === 'review' ? 'document' : null,
            'w' => 3000, 'h' => 2000, 'alt' => 'a grid', 'serve' => $state === 'public' ? self::SERVE : null, 'variants' => $variants, 'sizes' => $sizes,
        ];
    }

    /** @return array<string, mixed> */
    private static function variant(string $name, int $width, int $height, ?string $url): array
    {
        return ['name' => $name, 'width' => $width, 'height' => $height, 'url' => $url];
    }

    /** @param array<string, mixed> $item */
    private static function set(array $item): ?PhotoSet
    {
        return PhotoSet::from(['photos' => ['world' => 'public', 'items' => [$item]]], PasteMeta::fromArray(self::paste(['photo_count' => 1])));
    }

    public function test_true_widths_reach_the_island_in_order_and_an_aliased_thumb_is_listed_once(): void
    {
        $full = self::set(self::item([
            self::variant('thumb', 320, 213, self::BASE.'thumb'),
            self::variant('medium', 800, 533, self::BASE.'medium'),
            self::variant('display', 1600, 1067, self::BASE.'display'),
            self::variant('full', 3000, 2000, self::BASE.'full'),
        ], ['thumb', 'medium', 'display', 'full']));
        $this->assertNotNull($full);
        $island = json_decode($full->island()->toHtml(), true, 8, JSON_THROW_ON_ERROR);
        $this->assertIsArray($island);
        $this->assertSame([
            'att' => str_repeat('a', 32), 'position' => 0, 'width' => 3000, 'height' => 2000, 'caption' => 'a grid', 'state' => 'public',
            'variants' => [
                ['name' => 'thumb', 'width' => 320, 'height' => 213, 'url' => '/i/'.self::SERVE.'/thumb'],
                ['name' => 'medium', 'width' => 800, 'height' => 533, 'url' => '/i/'.self::SERVE.'/medium'],
                ['name' => 'display', 'width' => 1600, 'height' => 1067, 'url' => '/i/'.self::SERVE.'/display'],
                ['name' => 'full', 'width' => 3000, 'height' => 2000, 'url' => '/i/'.self::SERVE.'/full'],
            ],
        ], is_array($island['items'] ?? null) ? ($island['items'][0] ?? null) : null);

        $small = self::set(self::item([self::variant('thumb', 300, 200, self::BASE.'display'), self::variant('display', 300, 200, self::BASE.'display')], ['display']));
        $this->assertNotNull($small);
        $this->assertSame([['name' => 'thumb', 'width' => 300, 'height' => 200, 'url' => '/i/'.self::SERVE.'/display']], $small->items[0]->srcset(self::ID));
    }

    public function test_held_photos_point_at_the_owner_route_and_closed_photos_carry_nothing(): void
    {
        $held = self::set(self::item([self::variant('thumb', 320, 213, null), self::variant('display', 1600, 1067, null)], ['thumb', 'display'], 'review'));
        $this->assertNotNull($held);
        $this->assertSame(['/p/'.self::ID.'/photos/0/thumb', '/p/'.self::ID.'/photos/0/display'], array_column($held->items[0]->srcset(self::ID), 'url'));
        $closed = self::set(['alt' => ''] + self::item([], [], 'blocked'));
        $this->assertNotNull($closed);
        $this->assertSame([], $closed->items[0]->srcset(self::ID));
    }

    public function test_malformed_geometry_is_refused(): void
    {
        $thumb = self::variant('thumb', 320, 213, self::BASE.'thumb');
        $display = self::variant('display', 1600, 1067, self::BASE.'display');
        foreach ([
            [[$display, $thumb], ['thumb', 'display']],
            [[$display], ['thumb', 'display']],
            [[$thumb, self::variant('medium', 800, 533, self::BASE.'medium'), $display], ['thumb', 'display']],
            [[$thumb, self::variant('poster', 1, 1, null), $display], ['thumb', 'display']],
            [[$thumb, self::variant('display', 1600, 1067, self::BASE.'full')], ['thumb', 'display']],
            [[$thumb, self::variant('display', 1600, 1067, self::BASE.'display?x=1')], ['thumb', 'display']],
            [[$thumb, self::variant('display', 1600, 1067, 'javascript:alert(1)')], ['thumb', 'display']],
            [[$thumb, self::variant('display', 0, 1067, self::BASE.'display')], ['thumb', 'display']],
            [[$thumb, ['extra' => 1] + $display], ['thumb', 'display']],
            [[$thumb, $display, $display, $display, $display], ['thumb', 'display']],
        ] as $index => [$sizes, $variants]) {
            try {
                self::set(self::item($sizes, $variants));
                $this->fail('accepted case '.$index);
            } catch (CoreUnavailable $refused) {
                $this->assertSame('malformed', $refused->reason, (string) $index);
            }
        }
    }
}
