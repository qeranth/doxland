<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\Page;
use App\Core\Data\Reactions;
use App\Models\User;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class PastePageTest extends TestCase
{
    use RendersPages;

    /**
     * @param  array<string, mixed>  $paste
     * @param  array<string, bool>  $viewer
     * @param  array<string, mixed>  $extra
     * @param  list<string>|null  $lines
     */
    private function show(array $paste = [], array $viewer = [], array $extra = [], ?array $lines = null): string
    {
        $meta = self::meta($paste);
        $document = $meta->encrypted ? null : self::plainDocument($lines ?? ['eggs', 'bread', 'olive oil', 'tomatoes']);
        $user = $extra['__user'] ?? null;
        unset($extra['__user']);

        return $this->page('/p/'.self::ID, 'paste.show', self::pasteData($meta, self::viewerOf($viewer), $document, $extra), $user instanceof User ? $user : null);
    }

    public function test_the_chosen_layout_puts_the_title_one_meta_line_and_the_content_before_every_action(): void
    {
        $html = $this->show(extra: ['similar' => [self::meta(['id' => 'Sh0pp1ngL1st', 'title' => 'shopping list'])]]);
        $main = self::between($html, '<main', '</main>');
        $order = ['id="paste-title"', 'class="meta paste-meta"', 'class="doc', 'class="actions paste-actions"', 'id="about"', 'class="react-row"', 'id="similar-title"', 'id="comments-title"'];
        $last = -1;
        foreach ($order as $marker) {
            $at = mb_strpos($main, $marker);
            $this->assertNotFalse($at, $marker);
            $this->assertGreaterThan($last, $at, $marker);
            $last = $at;
        }
        $this->assertSame(1, self::nodes($html, '//p[contains(@class, "paste-meta")]'));
        $this->assertSame(['anonymous', '2 hours ago', '4 lines'], self::texts($html, '//p[contains(@class, "paste-meta")]/span[@class="seg"]/bdi'));
        $this->assertSame(1, self::nodes($html, '//p[contains(@class, "paste-meta")]//time[@tabindex="0" and @data-when="past" and @datetime="2026-11-04T10:00:00Z" and @title="Nov 4, 2026, 10:00 UTC"]'));
        $metaLine = self::between($html, 'class="meta paste-meta"', '</p>');
        $this->assertStringNotContainsString(' B<', $metaLine);
        $this->assertStringNotContainsString('UTC<', $metaLine);
        $this->assertSame(0, self::nodes($html, '//div[contains(@class, "paste-actions") and contains(@class, "top")]'));
    }

    public function test_the_action_row_has_three_actions_and_the_more_menu_keeps_report_and_delete_after_a_rule(): void
    {
        $html = $this->show(viewer: ['can_delete' => true, 'can_fork' => true]);
        $row = self::labels($html, '//div[contains(@class, "paste-actions")]/a | //div[contains(@class, "paste-actions")]/button');
        $this->assertSame(['[ copy ]', '[ share ]', '[ download ]'], $row);
        $this->assertSame(['[ share ]', '[ download ]'], self::labels($html, '//div[contains(@class, "paste-actions")]/a[@class="wide-only"]'));
        $this->assertSame(4, self::nodes($html, '//div[contains(@class, "paste-actions")]/a[@class="wide-only"]/span[@class="bk" and @aria-hidden="true"]'));
        $this->assertSame(1, self::nodes($html, '//div[contains(@class, "paste-actions")]/details[@class="menu more-menu"]/summary[@aria-haspopup="true"]'));
        $this->assertSame(['[ more v ]'], self::labels($html, '//details[@class="menu more-menu"]/summary'));
        $items = self::texts($html, '//div[contains(@class, "paste-actions")]/details[contains(@class, "more-menu")]/ul[@class="menu-list"]/li');
        $this->assertSame(['download', 'raw textjust the text, no page around it', 'edit a copy', 'about this paste', '', 'report', 'delete'], $items);
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "more-menu")]/ul/li[1][@class="phone-only"]/a[contains(@href, "/download")]'));
        $this->assertSame(1, self::nodes($html, '//ul[@class="menu-list"]/li[@class="sep" and @role="separator"]'));
        $this->assertSame(1, self::nodes($html, '//ul[@class="menu-list"]//a[@class="danger" and contains(@href, "/p/'.self::ID.'/delete")]'));
        $this->assertSame(2, self::nodes($html, '//a[@data-share and @data-share-url="http://127.0.0.1/p/'.self::ID.'"]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-copy="#paste-text" and @data-copy-toast="text" and not(@hidden) and contains(@class, "js-only")]'));
        $this->assertSame(['[ copy ]', '[ copied ]'], self::texts($html, '//button[@data-copy]/span[@class="w-set"]/span'));
        $this->assertSame(1, self::nodes($html, '//button[@data-copy]/span[@class="w-set"]/span[@data-label="copied" and @aria-hidden="true"]'));
        $share = self::texts($html, '//details[contains(@class, "share-menu") and contains(@class, "phone-only")]/ul[@class="menu-list"]/li');
        $this->assertSame(['share the link', 'copy the linkcopied', 'qr code'], $share);
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "share-menu")]//button[@data-share-copy="link" and @data-share-url="http://127.0.0.1/p/'.self::ID.'" and contains(@class, "js-only")]'));
        $this->assertSame(['[ share v ]'], self::labels($html, '//details[contains(@class, "share-menu")]/summary'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "share-menu")]/summary/span[@class="caret" and @aria-hidden="true" and .="v"]'));
    }

    public function test_a_reader_of_someone_elses_paste_never_gets_a_delete_link(): void
    {
        $html = $this->show(['owner_id' => self::OWNER, 'owner_name' => 'zoe_writes', 'owner_rank' => 'elite'], ['can_delete' => true, 'is_staff' => true]);
        $this->assertStringNotContainsString('/p/'.self::ID.'/delete', $html);
        $this->assertSame(1, self::nodes($html, '//ul[@class="menu-list"]//a[contains(@href, "/admin/pastes/'.self::ID.'")]'));
        $this->assertSame(['zoe_writes [elite]', '2 hours ago', '4 lines'], self::texts($html, '//p[contains(@class, "paste-meta")]/span[@class="seg"]/bdi'));
    }

    public function test_long_pastes_repeat_the_action_bar_above_the_content(): void
    {
        $lines = array_map(static fn (int $n): string => 'line '.$n, range(1, 61));
        $html = $this->show(['line_count' => 61], lines: $lines);
        $this->assertSame(1, self::nodes($html, '//div[contains(@class, "paste-actions") and contains(@class, "top") and @aria-label="paste actions, top"]'));
        $this->assertSame(2, self::nodes($html, '//div[contains(@class, "paste-actions")]'));
    }

    public function test_the_meta_line_reads_minutes_for_long_prose_and_names_edits_deadlines_and_views_left(): void
    {
        $meta = self::meta(['revision' => 2, 'updated_at' => '2026-11-04T11:00:00Z', 'revision_changes' => ['content'], 'expires_at' => '2026-11-07T12:00:00Z', 'line_count' => 9]);
        $html = $this->page('/p/'.self::ID, 'paste.show', self::pasteData($meta, self::viewerOf(), self::plainDocument(array_fill(0, 9, mb_trim(str_repeat('word ', 140))), 'text', 300)));
        $this->assertSame(['anonymous', '2 hours ago', '5 min read', 'edited', 'deletes in 3 days'], self::texts($html, '//p[contains(@class, "paste-meta")]/span[@class="seg"]/bdi'));
        $this->assertSame(1, self::nodes($html, '//p[contains(@class, "paste-meta")]//a[@href="http://127.0.0.1/p/'.self::ID.'/history" and text()="edited"]'));
        $far = self::meta(['expires_at' => '2026-12-04T12:00:00Z']);
        $html = $this->page('/p/'.self::ID, 'paste.show', self::pasteData($far, self::viewerOf(), self::plainDocument(['eggs'])));
        $this->assertStringNotContainsString('deletes', self::between($html, 'class="meta paste-meta"', '</p>'));
    }

    public function test_guests_see_real_counts_and_a_sign_in_link_while_readers_get_pressable_chips_and_the_picker(): void
    {
        $guest = $this->show();
        $this->assertSame(['+1 3', '<3 2'], self::texts($guest, '//div[@data-reactions]/span[@class="chip"]/span[@aria-hidden="true"]'));
        $this->assertSame(['agree, 3', 'love it, 2'], self::texts($guest, '//div[@data-reactions]/span[@class="chip"]/span[@class="sr-only"]'));
        $this->assertSame(0, self::nodes($guest, '//div[@data-reactions]//button'));
        $this->assertSame(1, self::nodes($guest, '//div[@data-reactions and @data-can="0"]/a[@href="http://127.0.0.1/login/back/p/'.self::ID.'"]'));
        $this->assertSame(1, self::nodes($guest, '//p[@class="next"]/a[@data-next and @href="http://127.0.0.1/p/'.self::ID.'/next"]'));

        $reader = $this->show(extra: ['canReact' => true, 'reactions' => new Reactions(['plus' => 3, 'heart' => 2], ['heart']), '__user' => self::user()]);
        $this->assertSame(1, self::nodes($reader, '//div[@data-reactions and @data-can="1" and @data-react-url="http://127.0.0.1/p/'.self::ID.'/react" and @data-target="paste:'.self::ID.'"]'));
        $this->assertSame(1, self::nodes($reader, '//div[@data-reactions]/form/button[@data-reaction="heart" and @aria-pressed="true" and @data-count="2" and @data-glyph="<3" and @aria-label="love it, 2"]'));
        $this->assertSame(1, self::nodes($reader, '//div[@data-reactions]/form[input[@name="reaction" and @value="heart"] and input[@name="on" and @value="0"]]'));
        $this->assertSame(6, self::nodes($reader, '//details[@class="picker"]//button[@data-reaction]'));
        $this->assertSame(['extra reactions for rich and elite'], self::texts($reader, '//details[@class="picker"]//p[@class="hint"]'));

        $owner = $this->show(viewer: ['is_owner' => true], extra: ['canReact' => true, '__user' => self::user()]);
        $this->assertSame(0, self::nodes($owner, '//div[@data-reactions]//button'));
    }

    public function test_protected_pastes_show_no_server_title_no_raw_text_and_no_discovery(): void
    {
        $html = $this->show(['visibility' => 'unlisted', 'encrypted' => true, 'title' => '', 'kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => []], extra: ['hasNext' => true]);
        $this->assertSame(['encrypted paste'], self::texts($html, '//h2[@id="paste-title"]/bdi[@data-e2e-title]'));
        $this->assertSame(['anonymous', '2 hours ago', 'encrypted'], self::texts($html, '//p[contains(@class, "paste-meta")]/span[@class="seg"]/bdi'));
        $this->assertSame(1, self::nodes($html, '//p[contains(@class, "paste-meta")]/span[@data-e2e-meta and @hidden]'));
        $this->assertStringNotContainsString('/raw/', $html);
        $this->assertStringNotContainsString('data-reactions', $html);
        $this->assertStringNotContainsString('data-next', $html);
        $this->assertSame(['unlocking in your browser…'], self::texts($html, '//div[@data-e2e-view]/p[@data-e2e-status]'));
        $this->assertSame(1, self::nodes($html, '//div[@data-e2e-view]/noscript'));
        $this->assertSame(1, self::nodes($html, '//button[@data-copy="#e2e-doc" and @hidden]'));
        $this->assertSame(2, self::nodes($html, '//a[@data-download-local and @download="'.self::ID.'.txt" and @hidden and not(@href)]'));
        $this->assertSame(1, self::nodes($html, '//div[contains(@class, "paste-actions")]/a[@class="wide-only" and @data-download-local]'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "more-menu")]/ul/li[1][@class="phone-only"]/a[@data-download-local]'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "more-menu")]/ul/li[last()][@class="phone-only"]/a[@href="http://127.0.0.1/verify"]'));
        $this->assertSame(['share the link', 'copy the link (it includes the key)copiedthe link is the key: anyone you give it to can read this paste. [ hide the key ] removes it from the address bar of this tab.', 'qr code'], self::texts($html, '//details[contains(@class, "share-menu")]/ul/li'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "share-menu")]//button[@data-share-copy="key" and @hidden]'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "share-menu")]//a[@data-share and @data-keep-fragment]'));
        $this->assertSame(1, self::nodes($html, '//a[@data-e2e-code-only and @hidden and @data-keep-fragment]'));
    }

    public function test_threads_indent_replies_fold_long_threads_and_mark_deleted_and_blocked_comments(): void
    {
        $root = '0199a2b4-0000-7000-8000-00000000c001';
        $replies = [];
        foreach (range(2, 5) as $n) {
            $replies[] = self::threadComment(['id' => '0199a2b4-0000-7000-8000-00000000c00'.$n, 'author_name' => 'zoe_writes', 'body' => 'reply '.$n, 'parent_id' => $root, 'root_id' => $root, 'depth' => 1]);
        }
        $orphan = self::threadComment(['id' => '0199a2b4-0000-7000-8000-00000000c009', 'root_id' => '0199a2b4-0000-7000-8000-00000000c008', 'parent_id' => null, 'depth' => 1, 'body' => 'orphan']);
        $blocked = self::threadComment(['id' => '0199a2b4-0000-7000-8000-00000000c00a', 'body' => 'from a blocked author', 'blocked' => true]);
        $comments = [self::threadComment(['id' => $root]), ...$replies, $orphan, $blocked];
        $html = $this->show(['comment_count' => 7], ['can_comment' => true], ['comments' => new Page($comments, null), 'commentFormToken' => str_repeat('t', 43), '__user' => self::user()]);
        $this->assertSame(3, self::nodes($html, '//div[@data-thread]'));
        $this->assertSame(1, self::nodes($html, '//article[@id="c-'.$root.'" and contains(@class, "depth-0")]'));
        $this->assertSame(2, self::nodes($html, '//div[@data-thread][1]/article[contains(@class, "depth-1")]'));
        $this->assertSame(['[ show 2 replies ]'], self::texts($html, '//details[@class="more-replies"]/summary'));
        $this->assertSame(2, self::nodes($html, '//details[@class="more-replies"]/article'));
        $this->assertSame(['[deleted comment]'], self::texts($html, '//p[@class="c-placeholder"]'));
        $this->assertSame(1, self::nodes($html, '//details[contains(@class, "c-blocked")]/article[@id="c-0199a2b4-0000-7000-8000-00000000c00a"]'));
        $this->assertSame(1, self::nodes($html, '//article[@id="c-'.$root.'"]//details[@class="reply"]/form[@data-reply="mert_codes"]/input[@name="parent_id" and @value="'.$root.'"]'));
        $this->assertSame(1, self::nodes($html, '//section[@id="comments"]/form/textarea[@id="comment-body" and @name="body" and @data-mentions]'));
        $this->assertSame(['[ post comment ]'], array_values(array_filter(self::texts($html, '//button[contains(@class, "btn") and contains(@class, "primary")]'), static fn (string $text): bool => $text === '[ post comment ]')));
        $this->assertSame(0, self::nodes($html, '//details[@class="reply"]//button[contains(@class, "primary")]'));
    }

    public function test_depth_three_comments_take_no_further_reply_and_closed_comments_say_so(): void
    {
        $deep = self::threadComment(['id' => '0199a2b4-0000-7000-8000-00000000c003', 'parent_id' => '0199a2b4-0000-7000-8000-00000000c002', 'root_id' => '0199a2b4-0000-7000-8000-00000000c001', 'depth' => 3]);
        $html = $this->show(viewer: ['can_comment' => true], extra: ['comments' => new Page([$deep], null), '__user' => self::user()]);
        $this->assertSame(0, self::nodes($html, '//article[contains(@class, "depth-3")]//details[@class="reply"]'));
        $closed = $this->show(['comments_enabled' => false], extra: ['__user' => self::user()]);
        $this->assertSame(['comments are closed on this paste.'], self::texts($closed, '//section[@id="comments"]/p[@class="meta"]'));
    }

    public function test_hostile_titles_comments_and_mentions_are_escaped(): void
    {
        $hostile = '<script>alert(1)</script>"\'&';
        $comment = self::threadComment(['body' => '@zoe_writes <img src=x onerror=alert(1)> @<b>x</b> @ghost_user', 'mentions' => ['zoe_writes']]);
        $html = $this->show(['title' => $hostile], extra: ['comments' => new Page([$comment], null)]);
        $this->assertStringNotContainsString('<script>alert', $html);
        $this->assertStringNotContainsString('<img src=x', $html);
        $this->assertStringContainsString('&lt;script&gt;alert(1)&lt;/script&gt;&quot;&#039;&amp;', $html);
        $this->assertSame(['@zoe_writes'], self::texts($html, '//div[@class="c-body"]/a[@class="mention" and @href="http://127.0.0.1/u/zoe_writes"]'));
        $this->assertSame(1, self::nodes($html, '//div[@class="c-body"]/a'));
        $this->assertStringContainsString('@ghost_user', self::between($html, '<div class="c-body"', '</div>'));
    }

    public function test_owners_learn_why_a_public_paste_is_not_listed_yet_and_no_legacy_window_exists(): void
    {
        $owned = ['owner_id' => self::OWNER, 'owner_name' => 'zoe_writes', 'discoverable' => false];
        $html = $this->show($owned, ['is_owner' => true, 'can_edit' => true]);
        $this->assertStringContainsString('[*] this paste is public. it can take a little while before it appears in the lists.', $html);
        $reader = $this->show(['discoverable' => false]);
        $this->assertStringNotContainsString('appears in the lists', $reader);
        $this->assertStringNotContainsString('data-next', $reader);
        $this->assertStringNotContainsString('/random', $reader);
        $this->assertSame(0, self::nodes($html, '//*[@data-legacy-convert]'));
    }

    public function test_the_about_panel_holds_the_technical_details_in_plain_words(): void
    {
        $html = $this->show(['size_bytes' => 1260]);
        $this->assertSame(['type', 'language of the text', 'size', 'lines', 'words', 'views', 'posted', 'deletes', 'versions', 'who can see it'], self::texts($html, '//details[@id="about"]/dl/dt'));
        $this->assertSame(['text', 'english', '1.2 KB', '4', '5', '41', 'Nov 4, 2026, 10:00 UTC', 'never', '1', 'everyone'], self::texts($html, '//details[@id="about"]/dl/dd'));
        $this->assertSame(1, self::nodes($html, '//ul[@class="menu-list"]//a[@data-about-open and @href="#about"]'));
    }
}
