<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\CoreUnavailable;
use App\Core\Data\CrewMember;
use App\Core\Data\CrewViewer;
use App\Core\Data\DmIdentity;
use App\Core\Data\PasteMeta;
use App\Core\Data\PhotoReview;
use App\Core\Data\PhotoSet;
use App\Core\Data\UserRef;
use App\Support\PasteExtras;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class Round7DataTest extends TestCase
{
    use FakesCore;

    /**
     * @param  callable(array<string, mixed>): mixed  $parse
     * @param  array<string, mixed>  $data
     */
    private static function refuses(callable $parse, array $data): bool
    {
        try {
            $parse($data);
        } catch (CoreUnavailable) {
            return true;
        }

        return false;
    }

    public function test_user_refs_are_exact_and_show_only_styles_the_rank_allows(): void
    {
        $ref = ['username' => 'alice_01', 'rank' => 'rich', 'role' => 'user', 'style' => ['colour' => 'ember', 'effect' => 'glow'], 'crew' => ['tag' => 'ink']];
        $parsed = UserRef::fromArray($ref);
        $this->assertSame(['colour' => 'ember', 'effect' => 'glow'], $parsed->style);
        $this->assertSame('ink', $parsed->crewTag());
        $this->assertSame($ref, $parsed->toArray());
        $this->assertNull(UserRef::fromArray(['style' => ['colour' => 'lemon', 'effect' => 'none']] + $ref)->style);
        $this->assertNull(UserRef::fromArray(['style' => ['colour' => 'ember', 'effect' => 'glitch']] + $ref)->style);
        $this->assertNull(UserRef::fromArray(['rank' => null] + $ref)->style);
        $this->assertNull(UserRef::fromArray(['role' => 'moderator'] + $ref)->style);
        $this->assertTrue(UserRef::fromArray(['role' => 'admin'] + $ref)->isStaff());
        $this->assertNull(UserRef::fromArray(['style' => ['colour' => null, 'effect' => 'none']] + $ref)->style);
        foreach ([
            $ref + ['extra' => 1],
            ['username' => 'Alice'] + $ref,
            ['role' => 'owner'] + $ref,
            ['style' => ['colour' => 'pink', 'effect' => 'none']] + $ref,
            ['style' => ['colour' => 'ember']] + $ref,
            ['crew' => ['tag' => 'INK']] + $ref,
            ['crew' => ['tag' => 'ink', 'name' => 'x']] + $ref,
        ] as $bad) {
            $this->assertTrue(self::refuses(UserRef::fromArray(...), $bad), (string) json_encode($bad));
        }
        $this->assertNull(UserRef::member([], 'author', null, null));
        $this->assertSame('alice_01', UserRef::member([], 'author', 'alice_01', null)?->username);
        $this->assertTrue(self::refuses(static fn (array $data): ?UserRef => UserRef::member($data, 'author', 'bob_02', null), ['author' => $ref]));
        $fallback = UserRef::member(['author' => null], 'author', 'alice_01', 'rich');
        $this->assertSame(['alice_01', 'rich', 'user', null, null], [$fallback?->username, $fallback?->rank, $fallback?->role, $fallback?->style, $fallback?->crew]);
    }

    public function test_photo_sets_match_the_paste_world_and_hide_held_items_from_strangers(): void
    {
        $paste = PasteMeta::fromArray(self::paste(['photo_count' => 1]));
        $item = static fn (int $position, string $state, ?string $hold = null, ?string $serve = null): array => [
            'att' => sprintf('%032x', $position + 1), 'position' => $position, 'state' => $state, 'hold_reason' => $hold,
            'w' => 10, 'h' => 10, 'alt' => '', 'serve' => $serve, 'variants' => ['display'],
            'sizes' => in_array($state, ['blocked', 'removed'], true) ? [] : array_map(static fn (string $name): array => ['name' => $name, 'width' => 10, 'height' => 10, 'url' => $serve === null ? null : 'http://127.0.0.1:21080/i/'.$serve.'/display'], ['thumb', 'display']),
        ];
        $set = PhotoSet::from(['photos' => ['world' => 'public', 'items' => [$item(1, 'review', 'document'), $item(0, 'public', null, str_repeat('S', 22))]]], $paste);
        $this->assertNotNull($set);
        $this->assertSame([0, 1], array_map(static fn ($photo): int => $photo->position, $set->items));
        $this->assertCount(1, $set->visible(false));
        $this->assertCount(2, $set->visible(true));
        $island = $set->island()->toHtml();
        $this->assertStringNotContainsString(sprintf('%032x', 2), $island);
        $decoded = json_decode($island, true, 8, JSON_THROW_ON_ERROR);
        $this->assertIsArray($decoded);
        $items = $decoded['items'] ?? null;
        $this->assertIsArray($items);
        $first = $items[0] ?? null;
        $this->assertIsArray($first);
        $this->assertSame(['att', 'position', 'width', 'height', 'caption', 'state', 'variants'], array_keys($first));
        $closed = PhotoSet::from(['photos' => ['world' => 'public', 'items' => [['variants' => [], 'state' => 'blocked'] + $item(0, 'blocked'), $item(1, 'public', null, str_repeat('S', 22))]]], $paste);
        $this->assertNotNull($closed);
        $this->assertSame([[], ['display']], array_map(static fn ($photo): array => $photo->variants, $closed->items));
        $this->assertTrue(self::refuses(static fn (array $data): ?PhotoSet => PhotoSet::from(['photos' => $data], $paste), ['world' => 'public', 'items' => [$item(0, 'removed')]]));

        foreach ([
            ['world' => 'e2e', 'items' => []],
            ['world' => 'public', 'items' => [$item(0, 'public')]],
            ['world' => 'public', 'items' => [$item(0, 'review')]],
            ['world' => 'public', 'items' => [$item(0, 'public', null, str_repeat('S', 22)), $item(0, 'pending')]],
            ['world' => 'public', 'items' => [$item(0, 'public', null, str_repeat('S', 22)), $item(1, 'public', null, str_repeat('T', 22))]],
            ['world' => 'public', 'items' => [['alt' => "a\u{202E}b"] + $item(0, 'pending')]],
            ['world' => 'public', 'items' => [['variants' => ['thumb']] + $item(0, 'pending')]],
        ] as $bad) {
            $this->assertTrue(self::refuses(static fn (array $data): ?PhotoSet => PhotoSet::from(['photos' => $data], $paste), $bad), (string) json_encode($bad));
        }
        $this->assertTrue(self::refuses(static fn (array $data): ?PhotoSet => PhotoSet::from(['photos' => null], $paste), []));
        $this->assertNull(PhotoSet::from([], PasteMeta::fromArray(self::paste())));
    }

    public function test_protected_buckets_round_up_within_the_rank_cap(): void
    {
        $this->assertSame([1, 2, 4, 4, 8, 8, 8, 8], array_map(static fn (int $n): ?int => PasteExtras::bucket($n, 8), range(1, 8)));
        $this->assertNull(PasteExtras::bucket(9, 8));
        $this->assertSame(16, PasteExtras::bucket(9, 16));
        $this->assertSame(24, PasteExtras::bucket(17, 24));
        $this->assertNull(PasteExtras::bucket(25, 24));
        $this->assertSame([], PasteExtras::attachments(''));
        $this->assertFalse(PasteExtras::attachments(str_repeat(' ', PasteExtras::MAX_ATTACHMENTS_BYTES + 1)));
        $this->assertFalse(PasteExtras::attachments('[{"position":0,"att_id":"'.str_repeat('a', 32).'","uploads":["0199a2b4-0000-7000-8000-000000000001"],"alt":"x"}]'));
        $this->assertFalse(PasteExtras::attachments('[{"position":0,"upload":"0199a2b4-0000-7000-8000-000000000001","att_id":"'.str_repeat('a', 32).'"}]'));
    }

    public function test_round_seven_objects_parse_exactly_what_core_sends(): void
    {
        $viewer = CrewViewer::fromArray(['role' => 'owner', 'invited' => false, 'requested' => false, 'can_ask' => false, 'key_epoch' => 0, 'rotation_due' => false, 'has_key' => false, 'has_grant' => false]);
        $this->assertSame(['owner', 0], [$viewer->role, $viewer->keyEpoch]);
        $stranger = CrewViewer::fromArray(['role' => null, 'invited' => false, 'requested' => true, 'can_ask' => false, 'key_epoch' => null, 'rotation_due' => null, 'has_key' => false, 'has_grant' => false]);
        $this->assertNull($stranger->role);
        $this->assertTrue(self::refuses(static fn (array $data): CrewViewer => CrewViewer::fromArray($data), ['role' => null, 'invited' => false, 'requested' => false, 'can_ask' => true, 'key_epoch' => 3, 'rotation_due' => false, 'has_key' => false, 'has_grant' => false]));
        $ref = ['username' => 'qa7_alice', 'rank' => null, 'role' => 'user', 'style' => null, 'crew' => ['tag' => 'ink']];
        $member = CrewMember::member(['user' => $ref, 'user_id' => '01a1bb7a-fb91-73b5-8fae-9c992474baa6', 'role' => 'owner', 'joined_day' => '2026-11-08']);
        $this->assertSame('2026-11-08', $member->joinedDay);
        $this->assertTrue(self::refuses(static fn (array $data): CrewMember => CrewMember::member($data), ['user' => $ref, 'user_id' => '01a1bb7a-fb91-73b5-8fae-9c992474baa6', 'role' => 'owner', 'joined_day' => [2026, 312]]));
        $pending = CrewMember::pending(['user' => $ref, 'user_id' => '01a1bb7a-fb91-73b5-8fae-9c992474baa6', 'expires_at' => '2026-11-15T15:00:00Z', 'signed' => null]);
        $this->assertNull($pending->role);
        $identity = DmIdentity::fromArray([
            'aik_version' => 1, 'roster_version' => 1, 'dxid' => str_repeat('A', 204), 'aki1' => str_repeat('B', 135), 'roster' => null,
            'devices' => [['device' => '01a1bb7a-fb91-73b5-8fae-9c992474baa6', 'added_day' => '2026-11-08', 'last_fetch_day' => null, 'one_time_keys' => 50, 'fallback_day' => '2026-11-08']],
            'previous' => null,
        ]);
        $this->assertCount(1, $identity->devices);
        $review = PhotoReview::fromArray([
            'paste' => self::paste(), 'att' => str_repeat('ac', 16), 'position' => 0, 'state' => 'review', 'hold_reason' => 'document',
            'w' => 1800, 'h' => 1300, 'alt' => '', 'variants' => ['thumb', 'medium', 'display', 'full'], 'reports' => 0, 'created_at' => '2026-11-08T14:54:41Z',
        ]);
        $this->assertSame(['review', 'document'], [$review->state, $review->holdReason]);
        $blocked = PhotoReview::fromArray([
            'paste' => self::paste(), 'att' => str_repeat('ac', 16), 'position' => 0, 'state' => 'blocked', 'hold_reason' => null,
            'w' => 1800, 'h' => 1300, 'alt' => '', 'variants' => [], 'reports' => 0, 'created_at' => '2026-11-08T14:54:41Z',
        ]);
        $this->assertSame([], $blocked->variants);
    }
}
