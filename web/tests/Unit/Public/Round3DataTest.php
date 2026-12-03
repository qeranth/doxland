<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\Admin\Data\Report;
use App\Core\CoreUnavailable;
use App\Core\Data\BulkResult;
use App\Core\Data\CollectionPage;
use App\Core\Data\Comment;
use App\Core\Data\Diff;
use App\Core\Data\Grant;
use App\Core\Data\PasteMeta;
use App\Core\Data\PublicStats;
use App\Core\Data\Revision;
use App\Core\Data\TrendingPage;
use App\Core\Data\Viewer;
use App\Support\FormTokens;
use App\Support\TextField;
use Closure;
use PHPUnit\Framework\Attributes\DataProvider;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class Round3DataTest extends TestCase
{
    use FakesCore;

    public function test_paste_meta_reads_round_three_members(): void
    {
        $paste = PasteMeta::fromArray(self::paste([
            'revision' => 3,
            'updated_at' => '2026-10-31T10:00:00Z',
            'revision_changes' => ['syntax', 'content'],
            'revision_message' => 'fix',
            'syntax_detected' => true,
            'forked_from' => ['paste_id' => 'Src000000001', 'revision' => 2],
            'forked_from_id' => 'Src000000001',
            'forked_from_rev' => 2,
        ]));
        $this->assertSame(3, $paste->revision);
        $this->assertSame(['content', 'syntax'], $paste->revisionChanges);
        $this->assertSame('2026-10-31T10:00:00+00:00', $paste->lastModified()->toIso8601String());
        $this->assertTrue($paste->forkedFrom?->available());
        $this->assertTrue($paste->syntaxDetected);
        $this->assertSame('Src000000001', $paste->forkedFromId);
        $this->assertTrue($paste->isListable());
        $this->assertTrue($paste->isEmbeddable());

        $unavailable = PasteMeta::fromArray(self::paste(['forked_from' => ['paste_id' => null, 'revision' => null]]));
        $this->assertFalse($unavailable->forkedFrom?->available());

        $legacy = self::paste();
        foreach (['revision', 'updated_at', 'revision_changes', 'revision_message', 'syntax_detected', 'forked_from', 'max_views', 'views_left', 'consumed', 'e2e'] as $key) {
            unset($legacy[$key]);
        }
        $defaults = PasteMeta::fromArray($legacy);
        $this->assertSame(1, $defaults->revision);
        $this->assertNull($defaults->maxViews);
        $this->assertFalse($defaults->isEphemeral());
        $this->assertSame(0, PasteMeta::rank('private', false));
        $this->assertSame(1, PasteMeta::rank('public', true));
        $this->assertSame(2, PasteMeta::rank('public', false));
    }

    /** @return iterable<string, array{0: array<string, mixed>}> */
    public static function malformedPastes(): iterable
    {
        yield 'revision without edit time' => [['revision' => 2]];
        yield 'edit time on revision one' => [['updated_at' => '2026-10-31T10:00:00Z']];
        yield 'edited before creation' => [['revision' => 2, 'updated_at' => '2026-10-31T08:00:00Z', 'revision_changes' => ['content']]];
        yield 'created change after an edit' => [['revision' => 2, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['created']]];
        yield 'unknown change' => [['revision' => 2, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['owner']]];
        yield 'revision over the cap' => [['revision' => 101, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['content']]];
        yield 'views left without a limit' => [['views_left' => 3]];
        yield 'views left above the limit' => [['max_views' => 3, 'views_left' => 4]];
        yield 'view limit on a burn paste' => [['max_views' => 3, 'views_left' => 3, 'burn_after_read' => true]];
        yield 'e2e on a plain paste' => [['e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']]];
        yield 'e2e version one' => [['encrypted' => true, 'syntax' => 'text', 'e2e' => ['v' => 1, 'id' => str_repeat('A', 43), 'mode' => 'key']]];
        yield 'e2e non canonical id' => [['encrypted' => true, 'syntax' => 'text', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 42).'B', 'mode' => 'key']]];
        yield 'e2e extra member' => [['encrypted' => true, 'syntax' => 'text', 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key', 'k' => 'x']]];
        yield 'detected syntax on an encrypted paste' => [['encrypted' => true, 'syntax' => 'text', 'syntax_detected' => true]];
        yield 'half a fork reference' => [['forked_from' => ['paste_id' => 'Src000000001', 'revision' => null]]];
        yield 'half a staff fork reference' => [['forked_from_id' => 'Src000000001', 'forked_from_rev' => null]];
        yield 'view limit tombstone unknown' => [['tombstone_reason' => 'exploded']];
    }

    /** @param array<string, mixed> $overrides */
    #[DataProvider('malformedPastes')]
    public function test_inconsistent_paste_meta_fails_closed(array $overrides): void
    {
        $this->expectException(CoreUnavailable::class);
        PasteMeta::fromArray(self::paste($overrides));
    }

    public function test_viewer_capabilities_default_to_false(): void
    {
        $viewer = Viewer::fromArray(self::viewer());
        foreach (['canEdit', 'canFork', 'canAppeal', 'canBookmark', 'bookmarked', 'canCollect', 'embeddable'] as $flag) {
            $this->assertFalse($viewer->{$flag});
        }
        $this->assertTrue(Viewer::fromArray(self::viewer(['can_edit' => true]))->canEdit);
        $this->expectException(CoreUnavailable::class);
        Viewer::fromArray(self::viewer() + ['can_edit' => 'yes']);
    }

    public function test_revisions_are_strict_about_removal_and_order(): void
    {
        $removed = Revision::fromArray(self::revision(['revision' => 2, 'changes' => ['content'], 'title' => '', 'size_bytes' => 0, 'line_count' => 0, 'removed' => ['at' => '2026-10-31T11:00:00Z', 'by' => 'staff']]));
        $this->assertTrue($removed->isRemoved());
        $this->assertSame('staff', $removed->removed?->by);

        $list = Revision::listFrom([self::revision(['revision' => 2, 'current' => true, 'superseded_at' => null, 'changes' => ['expiry', 'title']]), self::revision()], 'Ab3dE5gH9jK1');
        $this->assertSame(['title', 'expiry'], $list[0]->changes);

        foreach ([
            fn (): array => Revision::listFrom([self::revision(), self::revision(['revision' => 2, 'changes' => ['content']])]),
            fn (): array => Revision::listFrom([self::revision(['paste_id' => 'Other0000000'])], 'Ab3dE5gH9jK1'),
            fn (): Revision => Revision::fromArray(self::revision(['revision' => 2, 'changes' => ['content'], 'removed' => ['at' => '2026-10-31T11:00:00Z', 'by' => 'owner']])),
            fn (): Revision => Revision::fromArray(self::revision(['current' => true])),
            fn (): Revision => Revision::fromArray(self::revision(['revision' => 2, 'changes' => ['content', 'content']])),
            fn (): Revision => Revision::fromArray(self::revision(['revision' => 2, 'changes' => ['content'], 'removed' => ['at' => '2026-10-31T11:00:00Z', 'by' => 'robot'], 'title' => '', 'size_bytes' => 0, 'line_count' => 0])),
        ] as $case) {
            $this->assertMalformed($case);
        }
    }

    public function test_diffs_are_cross_checked_and_segments_validated(): void
    {
        $diff = self::diffJson();
        $parsed = Diff::fromArray($diff, 2, 3);
        $this->assertSame('@@ -10,2 +10,2 @@', $parsed->hunks[0]->header());
        $this->assertSame([['t', '    listen '], ['d', '8080']], $parsed->hunks[0]->lines[0]->segments);

        $this->assertMalformed(static fn (): Diff => Diff::fromArray($diff, 1, 3));
        foreach ([
            ['del', 10, null, [['t', 'x'], ['a', 'y']], false],
            ['ins', null, 10, [['t', "a\nb"]], false],
            ['del', 10, 10, [['t', 'x']], false],
            ['ins', null, 10, [['t', str_repeat('x', 2001)]], false],
            ['eq', 0, 1, [['t', 'x']], false],
            ['eq', 1, 1, [['t', 'x']], 'yes'],
            ['eq', 1, 1, [['t', 'x', 'extra']], false],
        ] as $line) {
            $this->assertMalformed(static fn (): Diff => Diff::fromArray(self::diffJson([$line]), 2, 3));
        }
        $identical = $diff;
        $identical['identical'] = true;
        $this->assertMalformed(static fn (): Diff => Diff::fromArray($identical, 2, 3));
    }

    public function test_grants_are_bounded_by_their_lifetime(): void
    {
        $now = 1_800_000_000;
        $this->assertTrue(Grant::valid('vg1.'.($now + 60).'.1.'.str_repeat('A', 43), $now));
        $this->assertTrue(Grant::valid('vg1.'.($now + 63).'.1.'.str_repeat('A', 43), $now));
        $this->assertFalse(Grant::valid('vg1.'.($now + 66).'.1.'.str_repeat('A', 43), $now));
        $this->assertFalse(Grant::valid('vg1.'.$now.'.1.'.str_repeat('A', 43), $now));
        $this->assertFalse(Grant::valid('vg1.'.($now + 30).'.1001.'.str_repeat('A', 43), $now));
        $this->assertFalse(Grant::valid('vg1.'.($now + 30).'.0.'.str_repeat('A', 43), $now));
        $this->assertMalformed(static fn (): Grant => Grant::fromArray(['token' => 'vg1.1800000060.1.'.str_repeat('A', 43), 'expires_at' => '2027-01-15T08:01:01Z', 'views_left' => null]));
    }

    public function test_report_targets_and_review_tokens(): void
    {
        $paste = Report::fromArray(self::report(), str_repeat('A', 177).'Q');
        $this->assertSame(str_repeat('A', 177).'Q', $paste->reviewToken);
        $this->assertNull(Report::fromArray(self::report(), str_repeat('A', 92))->reviewToken);
        $this->assertNull(Report::fromArray(self::report(), str_repeat('A', 177).'B')->reviewToken);
        $this->assertSame(str_repeat('A', 92), Report::fromArray(self::report(['comment_id' => '0199a2b4-0000-7000-8000-000000000001']), str_repeat('A', 92))->reviewToken);
        $collection = Report::fromArray(self::report(['paste_id' => null, 'collection_id' => 'Co11ection01']), str_repeat('A', 177).'Q');
        $this->assertNull($collection->reviewToken);
        $this->assertSame('Co11ection01', $collection->collectionId);
        $this->assertMalformed(static fn (): Report => Report::fromArray(self::report(['collection_id' => 'Co11ection01'])));
        $this->assertMalformed(static fn (): Report => Report::fromArray(self::report(['paste_id' => null])));
        $this->assertMalformed(static fn (): Report => Report::fromArray(self::report(['paste_id' => null, 'collection_id' => 'Co11ection01', 'comment_id' => '0199a2b4-0000-7000-8000-000000000001'])));
    }

    public function test_encrypted_comments_carry_only_an_envelope(): void
    {
        $comment = Comment::fromArray(self::comment(['body' => '', 'envelope' => str_repeat('A', 491)]));
        $this->assertTrue($comment->encrypted());
        $this->assertMalformed(static fn (): Comment => Comment::fromArray(self::comment(['body' => 'plain', 'envelope' => str_repeat('A', 491)])));
        $this->assertMalformed(static fn (): Comment => Comment::fromArray(self::comment(['body' => '', 'envelope' => str_repeat('A', 490)])));
        $this->assertMalformed(static fn (): Comment => Comment::fromArray(self::comment(['body' => ''])));
    }

    public function test_bulk_results_must_answer_every_target_in_order(): void
    {
        $result = static fn (array $results, bool $dryRun = true): array => [
            'bulk_id' => '0199a2b4-0000-7000-8000-00000000b001', 'action' => 'paste.hide', 'dry_run' => $dryRun, 'results' => $results,
            'applied' => count(array_filter($results, static fn (mixed $row): bool => is_array($row) && ($row['outcome'] ?? null) !== 'skipped')),
            'skipped' => count(array_filter($results, static fn (mixed $row): bool => is_array($row) && ($row['outcome'] ?? null) === 'skipped')),
        ];
        $ok = BulkResult::fromArray($result([
            ['target' => 'Ab3dE5gH9jK1', 'outcome' => 'would_apply', 'code' => null],
            ['target' => 'Zz9Yy8Xx7Ww6', 'outcome' => 'skipped', 'code' => 'invalid_transition'],
        ]), 'paste.hide', true, ['Ab3dE5gH9jK1', 'Zz9Yy8Xx7Ww6']);
        $this->assertSame(1, $ok->applied);
        $this->assertSame(1, $ok->skipped);
        $this->assertMalformed(static fn (): BulkResult => BulkResult::fromArray($result([['target' => 'Zz9Yy8Xx7Ww6', 'outcome' => 'would_apply', 'code' => null], ['target' => 'Ab3dE5gH9jK1', 'outcome' => 'would_apply', 'code' => null]]), 'paste.hide', true, ['Ab3dE5gH9jK1', 'Zz9Yy8Xx7Ww6']));
        $this->assertMalformed(static fn (): BulkResult => BulkResult::fromArray($result([['target' => 'Ab3dE5gH9jK1', 'outcome' => 'applied', 'code' => null]]), 'paste.hide', true, ['Ab3dE5gH9jK1']));
        $this->assertMalformed(static fn (): BulkResult => BulkResult::fromArray($result([['target' => 'Ab3dE5gH9jK1', 'outcome' => 'skipped', 'code' => null]]), 'paste.hide', true, ['Ab3dE5gH9jK1']));
        $this->assertMalformed(static fn (): BulkResult => BulkResult::fromArray($result([['target' => 'Ab3dE5gH9jK1', 'outcome' => 'applied', 'code' => null]], false), 'paste.remove', false, ['Ab3dE5gH9jK1']));
    }

    public function test_public_stats_need_thirty_consecutive_days(): void
    {
        $days = [];
        for ($i = 0; $i < 30; $i++) {
            $days[] = ['day' => gmdate('Y-m-d', 1_790_000_000 + $i * 86400), 'pastes' => $i];
        }
        $kinds = array_map(static fn (string $kind): array => ['kind' => $kind, 'pastes' => $kind === 'text' ? 21 : 1], ['text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art']);
        $data = ['days' => $days, 'syntaxes' => [['id' => 'python', 'name' => 'Python', 'pastes' => 4]], 'totals' => [
            'active_pastes' => 9, 'public_pastes' => 5, 'pastes_last_24h' => 1, 'pastes_30d' => 30, 'collections' => 2,
        ], 'kinds' => $kinds, 'kinds_pending' => 3, 'computed_at' => '2026-10-31T09:00:00Z'];
        $stats = PublicStats::fromArray($data, 12);
        $this->assertSame(29, $stats->maxDay());
        $this->assertSame(12, $stats->accounts);
        $this->assertSame(['text' => 21, 'code' => 1, 'mixed' => 1, 'data' => 1, 'log' => 1, 'diff' => 1, 'markdown' => 1, 'art' => 1], $stats->kinds);
        $this->assertSame(3, $stats->kindsPending);
        $swapped = $kinds;
        [$swapped[0], $swapped[1]] = [$swapped[1], $swapped[0]];
        foreach ([
            ['kinds' => array_slice($kinds, 0, 7)],
            ['kinds' => [...$kinds, ['kind' => 'person', 'pastes' => 1]]],
            ['kinds' => $swapped],
            ['kinds' => array_replace($kinds, [7 => ['kind' => 'art', 'pastes' => -1]])],
            ['kinds' => array_replace($kinds, [7 => ['kind' => 'art', 'pastes' => 1, 'label' => 'x']])],
            ['kinds_pending' => -1],
            ['kinds_pending' => '3'],
        ] as $override) {
            $this->assertMalformed(static fn (): PublicStats => PublicStats::fromArray(array_replace($data, $override)));
        }
        $missing = $data;
        unset($missing['kinds']);
        $this->assertMalformed(static fn (): PublicStats => PublicStats::fromArray($missing));
        $gap = $data;
        $gap['days'][5]['day'] = $gap['days'][6]['day'];
        $this->assertMalformed(static fn (): PublicStats => PublicStats::fromArray($gap));
        $short = $data;
        array_pop($short['days']);
        $this->assertMalformed(static fn (): PublicStats => PublicStats::fromArray($short));
    }

    public function test_trending_keeps_rank_order_and_drops_rows_that_stopped_being_listable(): void
    {
        $page = TrendingPage::fromArray(['computed_at' => '2026-10-31T09:00:00Z', 'items' => [
            ['rank' => 1, 'score' => 12.5, 'uniques' => 40, 'paste' => self::paste()],
            ['rank' => 3, 'score' => 4, 'uniques' => 9, 'paste' => self::paste(['id' => 'Unlisted0001', 'visibility' => 'unlisted'])],
            ['rank' => 4, 'score' => 3.5, 'uniques' => 7, 'paste' => self::paste(['id' => 'Burn00000001', 'burn_after_read' => true])],
        ]], 50);
        $this->assertCount(1, $page->items);
        $this->assertMalformed(static fn (): TrendingPage => TrendingPage::fromArray(['computed_at' => '2026-10-31T09:00:00Z', 'items' => [
            ['rank' => 2, 'score' => 2.0, 'uniques' => 9, 'paste' => self::paste()],
            ['rank' => 2, 'score' => 1.0, 'uniques' => 9, 'paste' => self::paste(['id' => 'Other0000000'])],
        ]], 50));
        $this->assertMalformed(static fn (): TrendingPage => TrendingPage::fromArray(['computed_at' => null, 'items' => [['rank' => 1, 'score' => 1.0, 'uniques' => 9, 'paste' => self::paste()]]], 50));
    }

    public function test_collection_pages_never_hand_unavailable_items_to_strangers(): void
    {
        $page = static fn (bool $owner, ?array $paste): array => [
            'collection' => self::collection(), 'viewer' => ['is_owner' => $owner, 'is_staff' => false, 'can_report' => true],
            'items' => [['position' => 1, 'paste_id' => 'Ab3dE5gH9jK1', 'note' => '', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => $paste]],
            'page' => 1, 'pages' => 1,
        ];
        $owned = CollectionPage::fromArray($page(true, null), 1);
        $this->assertTrue($owned->isOwner);
        $this->assertFalse($owned->canReport);
        $this->assertMalformed(static fn (): CollectionPage => CollectionPage::fromArray($page(false, null), 1));
        $this->assertMalformed(static fn (): CollectionPage => CollectionPage::fromArray($page(false, self::paste(['id' => 'Other0000000'])), 1));
        $this->assertMalformed(static fn (): CollectionPage => CollectionPage::fromArray($page(false, self::paste()), 2));
        $hidden = $page(false, self::paste());
        $hidden['collection']['status'] = 'hidden';
        $this->assertMalformed(static fn (): CollectionPage => CollectionPage::fromArray($hidden, 1));
    }

    public function test_text_fields_follow_the_shared_rules(): void
    {
        $this->assertSame('a b', TextField::line('  a b  ', 1, 10)->value);
        $this->assertSame('required', TextField::line('   ', 1, 10)->error);
        $this->assertSame('invalid', TextField::line("a\tb", 0, 10)->error);
        $this->assertSame('invalid', TextField::line("a\u{202E}b", 0, 10)->error);
        $this->assertSame('too_long', TextField::line('abcdefghijk', 0, 10)->error);
        $this->assertSame('contains_nul', TextField::block("a\0b", 0, 10)->error);
        $this->assertSame("a\n\tb", TextField::block("a\r\n\tb", 0, 10)->value);
        $this->assertSame('invalid', TextField::block("a\x07b", 0, 10)->error);
        $this->assertSame('invalid', TextField::block("a\u{2066}b", 0, 10)->error);
        $this->assertSame('too_short', TextField::block('short', 10, 20)->error);
        $this->assertSame('invalid_utf8', TextField::block("\xff", 0, 20)->error);
        $this->assertSame('invalid', TextField::line(['x'], 0, 20)->error);
        $this->assertSame('revision', FormTokens::resultPrefix('edit'));
        $this->assertSame('collection', FormTokens::resultPrefix('collection'));
    }

    /** @param Closure(): mixed $case */
    private function assertMalformed(Closure $case): void
    {
        try {
            $case();
        } catch (CoreUnavailable $exception) {
            $this->assertSame('malformed', $exception->reason);

            return;
        }
        $this->fail('expected a malformed core response');
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function report(array $overrides = []): array
    {
        return array_merge([
            'id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b', 'paste_id' => 'Ab3dE5gH9jK1', 'comment_id' => null, 'reason' => 'spam',
            'details' => '', 'reporter_id' => null, 'anonymous' => true, 'status' => 'open', 'created_at' => '2026-10-31T08:40:00Z',
            'resolved_at' => null, 'resolved_by' => null, 'resolution_note' => null,
        ], $overrides);
    }

    /**
     * @param  list<list<mixed>>|null  $lines
     * @return array<string, mixed>
     */
    public static function diffJson(?array $lines = null): array
    {
        return [
            'from' => 2, 'to' => 3, 'mode' => 'lines', 'identical' => false,
            'stats' => ['added' => 1, 'removed' => 1, 'unchanged' => 45],
            'hunks' => [[
                'old_start' => 10, 'old_count' => 2, 'new_start' => 10, 'new_count' => 2,
                'lines' => $lines ?? [
                    ['del', 10, null, [['t', '    listen '], ['d', '8080']], false],
                    ['ins', null, 10, [['t', '    listen '], ['a', '<script>']], false],
                    ['eq', 11, 11, [['t', "}\u{202E}"]], true],
                ],
            ]],
            'truncated' => false,
        ];
    }
}
