<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\CoreUnavailable;
use App\Core\Data\SearchPage;
use App\Core\Data\Snippet;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\TestCase;

final class SearchDataTest extends TestCase
{
    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function item(array $overrides = []): array
    {
        return array_merge([
            'id' => 'Ab3dE5gH9jK1',
            'title' => 'hello world',
            'owner_id' => null,
            'owner_name' => null,
            'syntax' => 'text',
            'visibility' => 'public',
            'status' => 'active',
            'tombstone_reason' => null,
            'encrypted' => false,
            'burn_after_read' => false,
            'has_password' => false,
            'comments_enabled' => true,
            'size_bytes' => 9,
            'line_count' => 1,
            'views' => 0,
            'comment_count' => 0,
            'pinned' => false,
            'created_at' => '2026-10-31T09:00:00Z',
            'expires_at' => null,
            'status_changed_at' => null,
            'snippet' => [['t', '… before '], ['m', 'hello'], ['t', ' after …']],
            'match' => 'fts',
        ], $overrides);
    }

    public function test_hits_carry_their_snippet_segments_match_and_page_mode(): void
    {
        $page = SearchPage::fromArray(['query' => 'hello', 'mode' => 'fuzzy', 'items' => [self::item(), self::item(['id' => 'Zz3dE5gH9jK1', 'snippet' => null, 'match' => 'fuzzy'])], 'next' => null]);
        $this->assertSame('fuzzy', $page->mode);
        $this->assertCount(2, $page->hits);
        $this->assertSame('fts', $page->hits[0]->match);
        $snippet = $page->hits[0]->snippet;
        $this->assertNotNull($snippet);
        $this->assertSame([['mark' => false, 'text' => '… before '], ['mark' => true, 'text' => 'hello'], ['mark' => false, 'text' => ' after …']], $snippet->segments);
        $this->assertSame('… before hello after …', $snippet->text());
        $this->assertNull($page->hits[1]->snippet);
        $this->assertSame(['Ab3dE5gH9jK1', 'Zz3dE5gH9jK1'], array_map(static fn ($paste): string => $paste->id, $page->pastes()->items));
    }

    public function test_invisible_and_bidi_characters_become_replacement_characters(): void
    {
        $snippet = Snippet::fromJson([['t', "a\u{202E}b\u{200B}c\x01d\u{FEFF}e"], ['m', "<b>x</b>\u{2066}"]]);
        $this->assertNotNull($snippet);
        $this->assertSame("a\u{FFFD}b\u{FFFD}c\u{FFFD}d\u{FFFD}e<b>x</b>\u{FFFD}", $snippet->text());
    }

    /** @return iterable<string, array{0: mixed}> */
    public static function badSnippets(): iterable
    {
        yield 'not a list' => [['t' => 'x']];
        yield 'empty' => [[]];
        yield 'unknown class' => [[['h', 'x']]];
        yield 'html class' => [[['<b>', 'x']]];
        yield 'three members' => [[['t', 'x', 'y']]];
        yield 'empty text' => [[['t', '']]];
        yield 'number text' => [[['t', 5]]];
        yield 'invalid utf8' => [[['t', "\xff"]]];
        yield 'too many segments' => [array_fill(0, 17, ['t', 'x'])];
        yield 'too many marks' => [[['m', 'a'], ['m', 'b'], ['m', 'c'], ['m', 'd']]];
        yield 'too long' => [[['t', str_repeat('x', 201)]]];
        yield 'a string' => ['hello'];
    }

    #[DataProvider('badSnippets')]
    public function test_malformed_snippets_fail_closed(mixed $snippet): void
    {
        $this->expectException(CoreUnavailable::class);
        Snippet::fromJson($snippet);
    }

    public function test_missing_members_and_oversized_pages_fail_closed(): void
    {
        foreach ([
            ['query' => 'q', 'mode' => 'fts', 'items' => [array_diff_key(self::item(), ['snippet' => 1])], 'next' => null],
            ['query' => 'q', 'mode' => 'fts', 'items' => [array_diff_key(self::item(), ['match' => 1])], 'next' => null],
            ['query' => 'q', 'mode' => 'semantic', 'items' => [], 'next' => null],
            ['query' => 'q', 'items' => [], 'next' => null],
            ['query' => 'q', 'mode' => 'fts', 'items' => array_fill(0, 51, self::item()), 'next' => null],
        ] as $data) {
            try {
                SearchPage::fromArray($data);
                $this->fail('accepted a malformed page');
            } catch (CoreUnavailable) {
                $this->addToAssertionCount(1);
            }
        }
    }
}
