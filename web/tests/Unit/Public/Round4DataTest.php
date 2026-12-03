<?php

declare(strict_types=1);

namespace Tests\Unit\Public;

use App\Core\Admin\Data\Preview;
use App\Core\CoreUnavailable;
use App\Core\Data\Intel\Kind;
use App\Core\Data\PasteMeta;
use App\Core\Data\Revision;
use App\Support\KindFilter;
use App\Support\ViewSwitch;
use Closure;
use PHPUnit\Framework\TestCase;

final class Round4DataTest extends TestCase
{
    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function meta(array $overrides = []): array
    {
        return array_merge([
            'id' => 'Ab3dE5gH9jK1', 'title' => 'hello', 'owner_id' => null, 'owner_name' => null, 'syntax' => 'text',
            'visibility' => 'public', 'status' => 'active', 'tombstone_reason' => null, 'encrypted' => false,
            'burn_after_read' => false, 'has_password' => false, 'comments_enabled' => true, 'size_bytes' => 5,
            'line_count' => 1, 'views' => 0, 'comment_count' => 0, 'pinned' => false, 'created_at' => '2026-10-31T09:00:00Z',
            'expires_at' => null, 'status_changed_at' => null,
        ], $overrides);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function revision(array $overrides = []): array
    {
        return array_merge([
            'paste_id' => 'Ab3dE5gH9jK1', 'revision' => 2, 'current' => true, 'title' => 'hello', 'syntax' => 'text',
            'syntax_detected' => false, 'visibility' => 'public', 'expires_at' => null, 'size_bytes' => 5, 'line_count' => 1,
            'changes' => ['display'], 'message' => '', 'created_at' => '2026-10-31T09:00:00Z', 'superseded_at' => null,
            'removed' => null, 'e2e' => null,
        ], $overrides);
    }

    /** @param Closure(): mixed $parse */
    private function assertMalformed(Closure $parse): void
    {
        try {
            $parse();
            $this->fail('accepted malformed data');
        } catch (CoreUnavailable $exception) {
            $this->assertSame('malformed', $exception->reason);
        }
    }

    public function test_paste_meta_reads_display_and_the_intel_members(): void
    {
        $paste = PasteMeta::fromArray(self::meta(['display' => 'auto', 'kind' => 'art', 'lang' => 'und', 'dir' => 'ltr']));
        $this->assertSame('auto', $paste->display);
        $this->assertSame(Kind::Art, $paste->kind);
        $this->assertSame('und', $paste->lang);
        $this->assertSame('ltr', $paste->dir);

        $pending = PasteMeta::fromArray(self::meta(['display' => 'text', 'kind' => null, 'lang' => null, 'dir' => null]));
        $this->assertSame('text', $pending->display);
        $this->assertNull($pending->kind);

        $rtl = PasteMeta::fromArray(self::meta(['display' => 'code', 'syntax' => 'python', 'kind' => 'code', 'lang' => 'fa', 'dir' => 'rtl']));
        $this->assertSame('rtl', $rtl->dir);
    }

    public function test_a_missing_display_follows_the_legacy_rule(): void
    {
        $this->assertSame('code', PasteMeta::fromArray(self::meta(['syntax' => 'python']))->display);
        $this->assertSame('auto', PasteMeta::fromArray(self::meta(['syntax' => 'python', 'syntax_detected' => true]))->display);
        $this->assertSame('auto', PasteMeta::fromArray(self::meta(['syntax' => 'text']))->display);
        $this->assertSame('auto', PasteMeta::fromArray(self::meta(['encrypted' => true]))->display);
        $this->assertSame('code', Revision::fromArray(self::revision(['syntax' => 'go']))->display);
        $this->assertSame('auto', Revision::fromArray(self::revision(['syntax' => 'go', 'syntax_detected' => true]))->display);
    }

    public function test_inconsistent_intel_members_are_refused(): void
    {
        foreach ([
            ['display' => 'html'],
            ['display' => 'text', 'syntax' => 'python'],
            ['display' => 'code', 'encrypted' => true],
            ['kind' => 'person', 'lang' => 'en', 'dir' => 'ltr'],
            ['kind' => 'text', 'lang' => 'en'],
            ['kind' => 'text', 'lang' => null, 'dir' => 'ltr'],
            ['kind' => null, 'lang' => 'en', 'dir' => null],
            ['kind' => 'text', 'lang' => 'xx', 'dir' => 'ltr'],
            ['kind' => 'text', 'lang' => 'en', 'dir' => 'auto'],
            ['kind' => 'text', 'lang' => 'en', 'dir' => 'ltr', 'encrypted' => true],
            ['kind' => 'text', 'lang' => 'en', 'dir' => 'ltr', 'status' => 'deleted', 'tombstone_reason' => 'expired', 'size_bytes' => 0, 'line_count' => 0],
            ['kind' => 1, 'lang' => 'en', 'dir' => 'ltr'],
        ] as $override) {
            $this->assertMalformed(static fn (): PasteMeta => PasteMeta::fromArray(self::meta($override)));
        }
        $this->assertMalformed(static fn (): Revision => Revision::fromArray(self::revision(['display' => 'text', 'syntax' => 'go'])));
        $this->assertMalformed(static fn (): Revision => Revision::fromArray(self::revision(['display' => 'all'])));
    }

    public function test_revision_changes_include_display_in_spec_order(): void
    {
        $revision = Revision::fromArray(self::revision(['changes' => ['expiry', 'display', 'title', 'content', 'syntax', 'visibility']]));
        $this->assertSame(['title', 'content', 'syntax', 'display', 'visibility', 'expiry'], $revision->changes);
        $this->assertMalformed(static fn (): Revision => Revision::fromArray(self::revision(['changes' => ['display', 'display']])));
        $this->assertMalformed(static fn (): Revision => Revision::fromArray(self::revision(['changes' => ['created', 'title', 'content', 'syntax', 'display', 'visibility', 'expiry']])));
        $paste = PasteMeta::fromArray(self::meta(['revision' => 2, 'updated_at' => '2026-10-31T10:00:00Z', 'revision_changes' => ['display']]));
        $this->assertSame(['display'], $paste->revisionChanges);
    }

    public function test_the_view_switch_lists_the_default_first(): void
    {
        $url = static fn (string $view): string => '/p/x/as/'.$view;
        $this->assertSame([
            ['view' => 'auto', 'url' => '/p/x', 'current' => true],
            ['view' => 'text', 'url' => '/p/x/as/text', 'current' => false],
            ['view' => 'code', 'url' => '/p/x/as/code', 'current' => false],
        ], ViewSwitch::links('auto', false, null, '/p/x', $url));
        $this->assertSame([
            ['view' => 'text', 'url' => '/p/x', 'current' => false],
            ['view' => 'code', 'url' => '/p/x/as/code', 'current' => true],
        ], ViewSwitch::links('text', false, 'code', '/p/x', $url));
        $this->assertSame([
            ['view' => 'code', 'url' => '/p/x', 'current' => true],
            ['view' => 'text', 'url' => '/p/x/as/text', 'current' => false],
        ], ViewSwitch::links('code', false, null, '/p/x', $url));
        $this->assertSame([
            ['view' => 'auto', 'url' => '/p/x', 'current' => false],
            ['view' => 'text', 'url' => '/p/x/as/text', 'current' => true],
            ['view' => 'code', 'url' => '/p/x/as/code', 'current' => false],
        ], ViewSwitch::links('auto', true, 'text', '/p/x', $url));
        $this->assertSame('auto', ViewSwitch::shown('auto', true, null));
        $this->assertSame('code', ViewSwitch::shown('code', false, null));
        $this->assertSame('text', ViewSwitch::shown('code', false, 'text'));
    }

    public function test_the_kind_filter_lists_all_first_and_checks_results(): void
    {
        $links = KindFilter::links(Kind::Diff, static fn (?Kind $kind): string => $kind === null ? '/archive' : '/archive/kind/'.$kind->value);
        $this->assertSame(['kind' => 'all', 'url' => '/archive', 'current' => false], $links[0]);
        $this->assertSame(['all', 'text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art'], array_column($links, 'kind'));
        $this->assertSame([false, false, false, false, false, false, true, false, false], array_column($links, 'current'));
        $text = PasteMeta::fromArray(self::meta(['display' => 'auto', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr']));
        $pending = PasteMeta::fromArray(self::meta());
        KindFilter::check(null, [$text, $pending]);
        KindFilter::check(Kind::Text, [$text]);
        $this->assertMalformed(static fn () => KindFilter::check(Kind::Text, [$text, $pending]));
        $this->assertMalformed(static fn () => KindFilter::check(Kind::Code, [$text]));
    }

    public function test_the_staff_preview_stays_plain(): void
    {
        $preview = Preview::fromArray(['mode' => 'plain', 'lines' => [[['tx', '<b>x</b>']]], 'truncated' => false]);
        $this->assertSame([[['tx', '<b>x</b>']]], $preview->content?->lines);
        $this->assertTrue(Preview::fromArray(['mode' => 'encrypted'])->isEncrypted());
        $this->assertMalformed(static fn (): Preview => Preview::fromArray(['mode' => 'document', 'view' => 'auto', 'document' => []]));
        $this->assertMalformed(static fn (): Preview => Preview::fromArray(['mode' => 'highlighted', 'lines' => [], 'truncated' => false]));
        $this->assertMalformed(static fn (): Preview => Preview::fromArray(['mode' => 'plain', 'lines' => array_fill(0, Preview::LINES + 1, []), 'truncated' => true]));
    }
}
