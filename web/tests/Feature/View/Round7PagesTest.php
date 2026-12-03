<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\Conversation;
use App\Core\Data\CrewMember;
use App\Core\Data\CrewPaste;
use App\Core\Data\LiveEvent;
use App\Core\Data\PasteMeta;
use App\Core\Data\PhotoReview;
use App\Core\Data\PhotoSet;
use App\Core\Data\PhotoView;
use App\Core\Data\Pick;
use App\Core\Data\UserRef;
use App\View\JsonScript;
use Carbon\CarbonImmutable;
use Illuminate\Support\HtmlString;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class Round7PagesTest extends TestCase
{
    use RendersPages;

    private const HOSTILE = '"><script>alert(1)</script><img src=x onerror=y>';

    private const ATT = '0123456789abcdef0123456789abcdef';

    private const PEER = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5c';

    private static function elite(?string $crew = 'ink'): UserRef
    {
        return UserRef::fromArray(['username' => 'zoe_writes', 'rank' => 'elite', 'role' => 'user', 'style' => ['colour' => 'sky', 'effect' => 'glow'], 'crew' => $crew === null ? null : ['tag' => $crew]]);
    }

    /** @param array<string, mixed> $overrides */
    private static function owned(array $overrides = []): PasteMeta
    {
        return self::meta(array_merge([
            'title' => self::HOSTILE,
            'owner_name' => 'zoe_writes',
            'owner_id' => self::OWNER,
            'owner_rank' => 'elite',
            'owner_ref' => ['username' => 'zoe_writes', 'rank' => 'elite', 'role' => 'user', 'style' => ['colour' => 'sky', 'effect' => 'glow'], 'crew' => ['tag' => 'ink']],
        ], $overrides));
    }

    private static function assertSafe(string $html): void
    {
        self::assertStringNotContainsString('<script>alert(1)', $html);
        self::assertStringNotContainsString('<img src=x', $html);
        self::assertStringNotContainsString(' style="', (string) preg_replace('/<script\b.*?<\/script>/s', '', $html));
    }

    public function test_the_live_feed_lists_real_events_with_styled_names_and_escaped_titles(): void
    {
        $at = CarbonImmutable::parse(self::NOW)->subMinutes(2);
        $events = [
            new LiveEvent(41, 'posted', $at, self::owned(['photo_count' => 3]), null, null),
            new LiveEvent(40, 'contest_voting', $at, null, '2026-w45', 'rain'),
            new LiveEvent(39, 'best', $at, null, '2026-w44', null),
            new LiveEvent(38, 'posted', $at, null, null, null),
        ];
        $html = $this->page('/live', 'live.index', ['events' => $events, 'seq' => 41, 'next' => null]);
        self::assertSafe($html);
        $this->assertSame(1, self::nodes($html, '//div[@data-live and @data-seq="41"]/ol[contains(@class, "plist")]'));
        $this->assertSame(3, self::nodes($html, '//ol[contains(@class, "live-list")]/li'));
        $this->assertSame(['+ zoe_writes <INK> [elite] posted ""><script>alert(1)</script><img src=x onerror=y>"', '# voting started in the contest "rain"'], array_slice(self::texts($html, '//p[@class="live-line"]'), 0, 2));
        $this->assertSame(1, self::nodes($html, '//li[contains(@class, "nm-row") and contains(@class, "nm-row-elite") and contains(@class, "nm-c-sky")]//a[contains(@class, "nm-fx-glow")]'));
        $this->assertStringContainsString('3 photos', implode(' ', self::texts($html, '//p[@class="m"]')));
        $this->assertSame(1, self::nodes($html, '//nav[contains(@class, "browse-tabs")]//li[@class="tab-aside"]/a[@href="http://127.0.0.1/live" and @aria-current="page"]'));
        $this->assertSame(['[ browse ]'], self::texts($html, '//header//a[@aria-current="page"]//span[@class="nav-t"]'));
        $this->assertSame(['browse'], self::texts($html, '//nav[@class="nav-main"]/@data-box'));
    }

    public function test_the_paste_of_the_day_shows_the_head_escaped_and_says_when_nothing_or_a_removed_pick(): void
    {
        $paste = self::owned();
        $pick = new Pick('2026-11-04', 'picked', $paste, 12.5, ['line one', '<b>bold</b>', "\u{202E}reversed"], null);
        $html = $this->page('/today', 'today.show', ['pick' => $pick, 'day' => '2026-11-04', 'isToday' => true]);
        self::assertSafe($html);
        $this->assertStringContainsString('&lt;b&gt;bold&lt;/b&gt;', $html);
        $this->assertSame(1, self::nodes($html, '//article[@class="today-pick"]//pre[@class="today-head" and @dir="auto"]'));
        $this->assertSame(['[ read it -> ]'], self::texts($html, '//article[@class="today-pick"]//a[contains(@class, "btn") and contains(@class, "primary")]'));
        $this->assertSame(1, self::nodes($html, '//article//a[contains(@class, "nm") and @href="http://127.0.0.1/u/zoe_writes"]'));
        $photo = new Pick('2026-11-03', 'picked', self::owned(['line_count' => 0, 'size_bytes' => 0]), 3.0, [], ['serve' => str_repeat('A', 22), 'w' => 800, 'h' => 600, 'alt' => self::HOSTILE]);
        $photoHtml = $this->page('/today', 'today.show', ['pick' => $photo, 'day' => '2026-11-03', 'isToday' => false]);
        self::assertSafe($photoHtml);
        $this->assertSame(1, self::nodes($photoHtml, '//p[@class="today-photo"]/img[@src="/i/'.str_repeat('A', 22).'/medium" and @width="800" and @height="600"]'));
        $this->assertStringContainsString('this pick was removed.', $this->page('/today', 'today.show', ['pick' => new Pick('2026-11-02', 'removed', null, null, [], null), 'day' => '2026-11-02', 'isToday' => false]));
        $this->assertStringContainsString('nothing was picked today.', $this->page('/today', 'today.show', ['pick' => null, 'day' => '2026-11-04', 'isToday' => true]));
        $days = $this->page('/days', 'today.days', ['picks' => [$pick, new Pick('2026-11-02', 'removed', null, null, [], null)], 'next' => null]);
        self::assertSafe($days);
        $this->assertSame(1, self::nodes($days, '//a[@href="http://127.0.0.1/today/2026-11-04"]'));
        $this->assertSame(['this pick was removed.'], self::texts($days, '//a[@href="http://127.0.0.1/today/2026-11-02"]'));
    }

    public function test_message_lists_requests_and_the_conversation_carry_the_client_hooks(): void
    {
        $user = self::user('user', 'ayla_dev');
        $conversation = new Conversation('0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5d', self::elite(), self::PEER, 'open', true, false, false, CarbonImmutable::parse(self::NOW)->subHour());
        $chats = $this->page('/messages', 'community.messages.index', ['conversations' => [$conversation], 'next' => null, 'counts' => ['conversations' => 1, 'requests' => 2], 'isFirst' => true], $user);
        $this->assertSame(['[ chats ]', '[ requests 2 ]'], self::texts($chats, '//main//nav[contains(@class, "tabs")]//a'));
        $this->assertSame(1, self::nodes($chats, '//li[contains(@class, "dm-unread") and @data-dm-row]//a[@href="http://127.0.0.1/messages/zoe_writes"]/span[@class="nm-wrap"]/span[contains(@class, "nm-c-sky")]'));
        $this->assertSame(0, self::nodes($chats, '//li[@data-dm-row]//a//a'));
        $this->assertSame(1, self::nodes($chats, '//li[@data-dm-row and @data-peer="'.self::PEER.'"]'));
        $this->assertSame(['[ new message ]'], self::texts($chats, '//a[contains(@class, "btn") and contains(@class, "primary") and @href="http://127.0.0.1/messages/new"]'));
        $requests = $this->page('/messages/requests', 'community.messages.requests', ['requests' => [$conversation], 'next' => null, 'counts' => null, 'isFirst' => true], $user);
        $this->assertSame(1, self::nodes($requests, '//form[@action="http://127.0.0.1/messages/zoe_writes/accept"]'));
        $this->assertSame(1, self::nodes($requests, '//form[@action="http://127.0.0.1/messages/zoe_writes/decline"]/input[@name="confirm" and @value="1"]'));
        $this->assertSame(1, self::nodes($requests, '//a[@href="http://127.0.0.1/messages/zoe_writes/report"]'));
        $show = $this->page('/messages/zoe_writes', 'community.messages.show', ['state' => 'ready', 'username' => 'zoe_writes', 'with' => self::elite(), 'withId' => self::PEER, 'me' => self::OWNER, 'conv' => ['id' => self::PEER, 'state' => 'open', 'muted' => false, 'mine' => false], 'canSend' => true], $user);
        $this->assertSame(1, self::nodes($show, '//div[@data-messages and @data-me="'.self::OWNER.'" and @data-with="'.self::PEER.'" and @data-with-name="zoe_writes" and @data-conv="'.self::PEER.'" and @data-state="ready"]'));
        $this->assertSame(1, self::nodes($show, '//h2[@data-dm-name]/span[@class="nm-wrap"]'));
        $this->assertSame(1, self::nodes($show, '//form[@data-dm-compose]//textarea[@data-dm-text and @maxlength="4000"]'));
        $this->assertSame(1, self::nodes($show, '//button[@data-dm-safety]'));
        $this->assertSame(1, self::nodes($show, '//ol[@data-dm-thread]'));
        $this->assertStringContainsString('messages need javascript, because they are encrypted on your device.', $show);
        $incoming = $this->page('/messages/zoe_writes', 'community.messages.show', ['state' => 'ready', 'username' => 'zoe_writes', 'with' => self::elite(), 'withId' => self::PEER, 'me' => self::OWNER, 'conv' => ['id' => self::PEER, 'state' => 'request', 'muted' => false, 'mine' => false], 'canSend' => false], $user);
        $this->assertStringContainsString('you do not follow this person. accept to reply.', $incoming);
        $this->assertSame(0, self::nodes($incoming, '//form[@data-dm-compose]'));
        $outgoing = $this->page('/messages/zoe_writes', 'community.messages.show', ['state' => 'request', 'username' => 'zoe_writes', 'with' => self::elite(), 'withId' => self::PEER, 'me' => self::OWNER, 'conv' => ['id' => self::PEER, 'state' => 'request', 'muted' => true, 'mine' => true], 'canSend' => false], $user);
        $this->assertStringContainsString('they will see your message when they accept your request.', $outgoing);
        $this->assertSame(1, self::nodes($outgoing, '//form[@action="http://127.0.0.1/messages/zoe_writes/unmute"]'));
        $new = $this->page('/messages/new', 'community.messages.new', ['username' => self::HOSTILE, 'error' => 'x'], $user);
        self::assertSafe($new);
        $this->assertStringContainsString('you cannot message this account.', $new);
        $report = $this->page('/messages/zoe_writes/report', 'community.messages.report', ['with' => self::elite(), 'withId' => self::PEER, 'me' => self::OWNER, 'conv' => ['id' => self::PEER, 'state' => 'open', 'muted' => false, 'mine' => false], 'reasons' => ['harassment', 'spam', 'illegal', 'other']], $user);
        $this->assertSame(4, self::nodes($report, '//input[@type="radio" and @name="reason"]'));
        $this->assertSame(1, self::nodes($report, '//form[@data-dm-report and @data-with="'.self::PEER.'"]//input[@type="hidden" and @name="items"]'));
        $this->assertSame(1, self::nodes($report, '//form[@data-dm-report]//*[@data-dm-report-list]'));
    }

    public function test_message_settings_default_to_everyone_and_list_devices(): void
    {
        $html = $this->page('/account/messages', 'account.messages', [
            'settings' => ['who' => 'nonsense', 'choices' => ['everyone', 'following', 'nobody']],
            'devices' => [['device' => self::PEER, 'added_day' => '2026-11-01', 'last_fetch_day' => null], ['device' => '"><x', 'added_day' => '2026-11-01', 'last_fetch_day' => null]],
            'identity' => null,
        ], self::user('user', 'ayla_dev'));
        $this->assertSame(1, self::nodes($html, '//input[@type="radio" and @name="who" and @value="everyone" and @checked]'));
        $this->assertSame(['everyone', 'following', 'friends', 'nobody'], self::texts($html, '//input[@type="radio" and @name="who"]/@value'));
        $this->assertSame(1, self::nodes($html, '//li[@data-device="'.self::PEER.'"]//form[@action="http://127.0.0.1/account/messages/devices/'.self::PEER.'/remove"]'));
        $this->assertSame(1, self::nodes($html, '//li[@data-device]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-dm-forget]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-dm-reset and contains(@class, "danger")]'));
    }

    /** @return array<string, mixed> */
    private static function crew(string $textState = 'clear', string $policy = 'anyone'): array
    {
        return ['id' => self::PEER, 'tag' => 'ink', 'name' => 'Ink <b>Collective</b>', 'description' => self::HOSTILE."\nsecond line", 'members' => 12,
            'created_at' => CarbonImmutable::parse('2026-11-01T10:00:00Z'), 'join_policy' => $policy, 'state' => 'active', 'text_state' => $textState];
    }

    /** @return array<string, mixed> */
    private static function crewViewer(?string $role, bool $canAsk = false): array
    {
        return ['role' => $role, 'invited' => false, 'requested' => false, 'can_ask' => $canAsk, 'epoch' => 3, 'rotation_due' => false];
    }

    public function test_crew_pages_escape_names_hide_unchecked_text_and_carry_the_key_hooks(): void
    {
        $members = new CrewPaste(self::owned(['id' => 'Mem000000001', 'visibility' => 'crew', 'encrypted' => true, 'title' => '', 'e2e' => null, 'kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => [], 'crew' => ['tag' => 'ink', 'mode' => 'members']]), 'members', 3, str_repeat('E', 782), str_repeat('R', 43));
        $public = new CrewPaste(self::owned(['crew' => ['tag' => 'ink', 'mode' => 'public']]), 'public', null, null);
        $html = $this->page('/crew/ink', 'crew.show', ['crew' => self::crew(), 'viewer' => self::crewViewer('member'), 'pastes' => [$members, $public], 'next' => null, 'isFirst' => true], self::user('user', 'ayla_dev'));
        self::assertSafe($html);
        $this->assertSame(1, self::nodes($html, '//div[@data-crew and @data-tag="ink" and @data-id="'.self::PEER.'" and @data-role="member" and @data-epoch="3"]'));
        $this->assertSame(['Ink <b>Collective</b> <INK>'], self::texts($html, '//div[@class="crew-head"]/h2'));
        $this->assertSame(1, self::nodes($html, '//li[@data-crew-paste="Mem000000001"]//span[@data-crew-title]'));
        $this->assertSame(1, self::nodes($html, '//li[@data-crew-paste="Mem000000001" and @data-root="'.str_repeat('R', 43).'" and @data-entry="'.str_repeat('E', 782).'" and @data-epoch="3"]'));
        $this->assertSame(['[ pastes ]', '[ members ]', '[ chat ]'], self::texts($html, '//main//nav[contains(@class, "tabs")]//a'));
        $this->assertSame(['crew'], self::texts($html, '//main/@data-tabs'));
        $stranger = $this->page('/crew/ink', 'crew.show', ['crew' => self::crew('checking'), 'viewer' => self::crewViewer(null, true), 'pastes' => [], 'next' => null, 'isFirst' => true], self::user('user', 'deniz_ops'));
        $this->assertSame(['<INK>'], self::texts($stranger, '//div[@class="crew-head"]/h2'));
        $this->assertStringNotContainsString('second line', $stranger);
        $this->assertSame(1, self::nodes($stranger, '//form[@action="http://127.0.0.1/crew/ink/ask"]'));
        $invite = $this->page('/crew/ink', 'crew.show', ['crew' => self::crew('clear', 'invite'), 'viewer' => self::crewViewer(null), 'pastes' => [], 'next' => null, 'isFirst' => true], self::user('user', 'deniz_ops'));
        $this->assertStringContainsString('this crew takes new members by invitation only.', $invite);
        $member = new CrewMember(self::elite(), 'member', '2026-11-02', null);
        $owner = new CrewMember(UserRef::plain('ayla_dev', null), 'owner', '2026-11-01', null);
        $list = $this->page('/crew/ink/members', 'crew.members', ['crew' => self::crew(), 'viewer' => self::crewViewer('owner'), 'members' => [$owner, $member], 'invites' => [new CrewMember(UserRef::plain('deniz_ops', null), null, null, CarbonImmutable::parse('2026-11-09T00:00:00Z'))], 'requests' => [], 'next' => null], self::user('user', 'ayla_dev'));
        $this->assertSame(1, self::nodes($list, '//form[@action="http://127.0.0.1/crew/ink/invite"]//input[@name="username" and @pattern="[a-z0-9_]{3,24}"]'));
        $this->assertSame(1, self::nodes($list, '//form[@action="http://127.0.0.1/crew/ink/members/zoe_writes/remove"]//button[@data-confirm="remove zoe_writes from <INK>?"]'));
        $this->assertSame(1, self::nodes($list, '//form[@action="http://127.0.0.1/crew/ink/invites/deniz_ops/cancel"]'));
        $this->assertSame(0, self::nodes($list, '//form[@action="http://127.0.0.1/crew/ink/members/ayla_dev/remove"]'));
    }

    public function test_crew_forms_and_the_account_crew_page(): void
    {
        $user = self::user('user', 'ayla_dev');
        $new = $this->page('/crews/new', 'crew.new', ['crew' => null, 'viewer' => null, 'already' => null, 'values' => ['name' => self::HOSTILE, 'tag' => 'ink']], $user);
        self::assertSafe($new);
        $this->assertSame(1, self::nodes($new, '//form[@action="http://127.0.0.1/crews/new"]//input[@name="tag" and @pattern="[A-Za-z][A-Za-z0-9]{1,4}" and @value="ink"]'));
        $this->assertStringContainsString('crews that organise harassment or target people are removed.', $new);
        $already = $this->page('/crews/new', 'crew.new', ['crew' => null, 'viewer' => null, 'already' => 'ink', 'values' => []], $user);
        $this->assertSame(0, self::nodes($already, '//form[@action="http://127.0.0.1/crews/new"]'));
        $this->assertSame(1, self::nodes($already, '//a[@href="http://127.0.0.1/crew/ink"]'));
        $settings = $this->page('/crew/ink/settings', 'crew.settings', ['crew' => self::crew(), 'viewer' => self::crewViewer('owner')], $user);
        $this->assertSame(1, self::nodes($settings, '//form[@action="http://127.0.0.1/crew/ink/delete"]//button[contains(@class, "danger")]'));
        $this->assertSame(1, self::nodes($settings, '//form[@action="http://127.0.0.1/crew/ink/transfer"]'));
        $admin = $this->page('/crew/ink/settings', 'crew.settings', ['crew' => self::crew(), 'viewer' => self::crewViewer('admin')], $user);
        $this->assertSame(0, self::nodes($admin, '//form[@action="http://127.0.0.1/crew/ink/delete"]'));
        $this->assertSame(0, self::nodes($admin, '//input[@name="tag"]'));
        $account = $this->page('/account/crew', 'account.crew', ['crew' => null, 'invites' => [['tag' => 'ink', 'name' => self::HOSTILE, 'by' => self::elite(), 'expires_at' => CarbonImmutable::parse('2026-11-09T00:00:00Z')], ['tag' => '"x', 'name' => null, 'by' => null, 'expires_at' => null]], 'request' => null, 'invitesEnabled' => false], $user);
        self::assertSafe($account);
        $this->assertSame(1, self::nodes($account, '//form[@action="http://127.0.0.1/crew/ink/join"]'));
        $this->assertSame(1, self::nodes($account, '//li[@class="acct-line"]/span/bdi[@dir="auto"]'));
        $this->assertSame(1, self::nodes($account, '//li[@class="acct-line"]/span/span[@class="meta" and starts-with(normalize-space(.), "· invited by")]/span[@class="nm-wrap"]'));
        $this->assertSame(1, self::nodes($account, '//input[@type="checkbox" and @name="invites" and not(@checked)]'));
        $this->assertSame(1, self::nodes($account, '//a[@href="http://127.0.0.1/crews/new"]'));
    }

    public function test_public_photos_reserve_their_boxes_and_protected_slots_wait_for_the_client(): void
    {
        $pending = new PhotoView(self::ATT, 0, PhotoSet::PUBLIC, 'pending', null, 1200, 900, self::HOSTILE, ['thumb', 'medium', 'display'], null, []);
        $public = new PhotoView(str_repeat('b', 32), 1, PhotoSet::PUBLIC, 'public', null, 800, 800, '', ['thumb', 'medium'], str_repeat('S', 22), [], [
            ['name' => 'thumb', 'width' => 320, 'height' => 320, 'path' => '/i/'.str_repeat('S', 22).'/thumb'],
            ['name' => 'medium', 'width' => 800, 'height' => 800, 'path' => '/i/'.str_repeat('S', 22).'/medium'],
        ]);
        $paste = self::meta(['photo_count' => 1, 'owner_id' => self::OWNER]);
        $html = $this->page('/p/'.self::ID, 'paste.show', self::pasteData($paste, self::viewerOf(['is_owner' => true]), self::plainDocument(['one']), ['photos' => [$pending, $public]]));
        self::assertSafe($html);
        $this->assertSame(1, self::nodes($html, '//ol[contains(@class, "ph-grid") and contains(@class, "ph-n2") and @data-count="2" and @data-world="public"]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-att="'.str_repeat('b', 32).'"]/img[@src="/i/'.str_repeat('S', 22).'/medium" and @width="800" and @height="800" and @alt="photo 2 of 2" and @srcset="/i/'.str_repeat('S', 22).'/thumb 320w, /i/'.str_repeat('S', 22).'/medium 800w" and @sizes="(min-width: 900px) 360px, calc(50vw - 20px)"]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-att="'.self::ATT.'"]/img[contains(@src, "/p/'.self::ID.'/photos/0/medium")]'));
        $this->assertStringContainsString('being checked. others will see it soon.', $html);
        $this->assertStringContainsString('1 photo', implode(' ', self::texts($html, '//p[contains(@class, "paste-meta")]')));
        $slots = [new PhotoView(self::ATT, 0, PhotoSet::E2E, 'public', null, null, null, '', [], null, []), new PhotoView(str_repeat('c', 32), 1, PhotoSet::E2E, 'public', null, null, null, '', [], null, [])];
        $protected = self::meta(['visibility' => 'unlisted', 'encrypted' => true, 'title' => '', 'photo_count' => 2, 'e2e' => null, 'kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => []]);
        $island = JsonScript::encode(['world' => 'e2e', 'manifest' => null, 'slots' => []]);
        $locked = $this->page('/p/'.self::ID, 'paste.show', self::pasteData($protected, self::viewerOf(), null, ['photos' => $slots, 'photosIsland' => $island]));
        $this->assertSame(1, self::nodes($locked, '//ol[contains(@class, "ph-grid") and @data-slots="2" and @data-unreadable="this photo could not be opened."]'));
        $this->assertSame(2, self::nodes($locked, '//button[@data-att and @disabled and not(img)]'));
        $this->assertSame(1, self::nodes($locked, '//script[@id="doxland-photos" and @type="application/json"]'));
        $this->assertStringContainsString('<span data-photos-count>photos</span>', $locked);
    }

    public function test_the_paste_page_offers_random_keep_the_crew_line_and_the_keyring_islands(): void
    {
        $paste = self::meta(['visibility' => 'unlisted', 'encrypted' => true, 'title' => '', 'owner_id' => self::OWNER, 'e2e' => null, 'crew' => null, 'kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => []]);
        $vault = JsonScript::encode(['root' => 'r', 'entry' => null, 'version' => 0, 'paste' => self::ID]);
        $html = $this->page('/p/'.self::ID, 'paste.show', self::pasteData($paste, self::viewerOf(['is_owner' => true]), null, ['vault' => $vault, 'canKeep' => true, 'crewLine' => ['tag' => 'ink', 'mode' => 'members'], 'crewKey' => new HtmlString('{"epoch":3}')]));
        $this->assertSame(1, self::nodes($html, '//script[@id="doxland-vault"]'));
        $this->assertSame(1, self::nodes($html, '//script[@id="doxland-crew-key"]'));
        $this->assertSame(1, self::nodes($html, '//p[@data-vault-note and @hidden]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-vault-keep and @hidden]'));
        $this->assertSame(['<INK> · members only'], self::texts($html, '//p[contains(@class, "crew-line")]'));
        $public = $this->page('/p/'.self::ID, 'paste.show', self::pasteData(self::meta(), self::viewerOf(), self::plainDocument(['one'])));
        $this->assertSame(['[ next paste -> ]'], self::texts($public, '//p[@class="next"]/a[@data-next]'));
        $this->assertSame(['random paste ->'], self::texts($public, '//p[@class="next"]/a[@class="next-random"]/span[@class="wide-only"]'));
        $this->assertSame(['random ->'], self::texts($public, '//p[@class="next"]/a[@class="next-random"]/span[@class="phone-only"]'));
        $this->assertSame(0, self::nodes($public, '//script[@id="doxland-vault"]'));
    }

    public function test_the_paste_form_offers_photos_only_to_accounts_and_the_crew_choices_to_members(): void
    {
        $data = [
            'values' => ['title' => '', 'content' => '', 'syntax' => 'auto', 'display' => 'auto', 'expiry' => '1M', 'visibility' => 'public', 'comments_enabled' => true, 'burn_after_read' => false, 'max_views' => ''],
            'fieldErrors' => [], 'retryAfter' => null, 'displays' => ['auto', 'text', 'code'], 'syntaxes' => ['auto' => 'find out automatically'], 'fork' => null, 'forkEnvelope' => null,
            'expiries' => ['1M'], 'visibilities' => ['public', 'unlisted'], 'challenge' => null, 'powRequired' => false, 'contentMax' => 1_572_864, 'fieldsMeta' => [],
            'guest' => true, 'formToken' => str_repeat('f', 43), 'who' => 'public', 'canPrivate' => false, 'contest' => null, 'termTitle' => null,
        ];
        $guest = $this->page('/new', 'paste.new', $data);
        $this->assertStringContainsString('sign in to add photos.', $guest);
        $this->assertSame(0, self::nodes($guest, '//fieldset[@data-photos]'));
        $member = $this->page('/new', 'paste.new', ['guest' => false, 'canPrivate' => true, 'photos' => ['world' => 'e2e', 'max' => 24, 'start_url' => 'http://127.0.0.1/uploads', 'allowance' => ['e2e' => 480, 'public' => 240], 'public_off' => true], 'crew' => ['tag' => 'ink', 'id' => self::PEER, 'epoch' => 3, 'can_members' => true]] + $data, self::user('user', 'zoe_writes'));
        $this->assertSame(1, self::nodes($member, '//fieldset[@data-photos and @data-world="e2e" and @data-max="24" and @data-slots-left="480" and @data-photos-left="240" and @data-public-off="1" and @data-guest="0"]'));
        foreach (['//input[@type="file" and @data-photos-input and @multiple and @accept="image/jpeg,image/png,image/webp,image/gif"]', '//button[@data-photos-add and @class="ph-zone"]', '//ul[@class="ph-tiles"]', '//input[@data-photos-alt and @maxlength="280"]', '//p[@data-photos-status and @aria-live="polite"]', '//p[@data-photos-summary]'] as $hook) {
            $this->assertSame(1, self::nodes($member, '//fieldset[@data-photos]'.$hook), $hook);
        }
        $this->assertSame(0, self::nodes($member, '//input[@data-photos-camera] | //button[@data-photos-camera-add]'));
        $this->assertSame(['[ + add photos ]'], self::texts($member, '//button[@data-photos-add]/span[@class="ph-zone-l"]'));
        $this->assertSame(['up to 24 photos · location and camera details are removed'], self::texts($member, '//button[@data-photos-add]/span[@class="ph-zone-h"]'));
        $this->assertSame(0, self::nodes($member, '//fieldset[@data-photos]//p[contains(@class, "hint") and not(@data-photos-public-off) and not(ancestor::noscript)]'));
        $this->assertSame(1, self::nodes($member, '//input[@type="radio" and @name="visibility" and @value="crew" and @disabled and @data-crew-ready="1"]'));
        $this->assertSame(['my crew <INK> only'], self::texts($member, '//label[@class="card" and input[@value="crew"]]/span[@class="card-name"]'));
        $this->assertSame(1, self::nodes($member, '//input[@type="checkbox" and @name="crew_public" and @value="1"]'));
        $this->assertSame(1, self::nodes($member, '//fieldset[@data-crew and @data-tag="ink" and @data-epoch="3"]'));
    }

    public function test_photo_reports_post_to_the_photo_and_offer_the_key_for_protected_photos(): void
    {
        $paste = self::meta(['visibility' => 'unlisted', 'encrypted' => true, 'title' => '', 'e2e' => null, 'kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => []]);
        $html = $this->page('/p/'.self::ID.'/report/photo/'.self::ATT, 'paste.report', ['paste' => $paste, 'commentId' => null, 'reasons' => ['spam', 'other'], 'guest' => false, 'challenge' => null, 'target' => 'photo', 'att' => self::ATT, 'photosIsland' => JsonScript::encode(['world' => 'e2e']), 'envelope' => JsonScript::encode('QUJD')], self::user('user', 'ayla_dev'));
        $this->assertSame(['report this photo'], self::texts($html, '//main//h2'));
        $this->assertSame(1, self::nodes($html, '//form[@action="http://127.0.0.1/p/'.self::ID.'/report/photo/'.self::ATT.'"]//div[@data-photo-attach and @data-att="'.self::ATT.'"]//input[@type="checkbox" and @checked]'));
        $this->assertSame(1, self::nodes($html, '//form//script[@id="doxland-e2e-envelope"]'));
        $this->assertStringContainsString('let the moderators see this photo', $html);
        $sealed = $this->page('/p/'.self::ID.'/report/photo/'.self::ATT, 'paste.report', ['paste' => $paste, 'commentId' => null, 'reasons' => ['spam'], 'guest' => false, 'challenge' => null, 'target' => 'photo', 'att' => self::ATT, 'photosIsland' => JsonScript::encode(['world' => 'e2e'])], self::user('user', 'ayla_dev'));
        $this->assertSame(0, self::nodes($sealed, '//div[@data-photo-attach]'));
        $odd = $this->page('/p/'.self::ID.'/report', 'paste.report', ['paste' => $paste, 'commentId' => null, 'reasons' => ['spam'], 'guest' => false, 'challenge' => null, 'target' => 'photo', 'att' => '"><x'], self::user('user', 'ayla_dev'));
        $this->assertSame(['report this paste'], self::texts($odd, '//main//h2'));
    }

    public function test_staff_photo_today_and_crew_pages(): void
    {
        $staff = self::user('admin', 'qa_admin');
        $review = new PhotoReview(self::owned(), self::ATT, 2, 'review', 'document', 1200, 800, self::HOSTILE, ['thumb', 'display'], CarbonImmutable::parse(self::NOW), 0);
        $index = $this->page('/admin/photos', 'admin.photos.index', ['items' => [$review], 'next' => null, 'isFirst' => true], $staff);
        self::assertSafe($index);
        $this->assertSame(1, self::nodes($index, '//a[@href="http://127.0.0.1/admin/photos/'.self::ID.'/2"]/img[@src="http://127.0.0.1/admin/photos/'.self::ID.'/2/thumb"]'));
        $this->assertStringContainsString('looks like an identity document', $index);
        $show = $this->page('/admin/photos/'.self::ID.'/2', 'admin.photos.show', ['photo' => $review, 'sources' => ['display' => 'http://127.0.0.1/admin/photos/'.self::ID.'/2/display'], 'audit' => []], $staff);
        self::assertSafe($show);
        $this->assertSame(1, self::nodes($show, '//form[@action="http://127.0.0.1/admin/photos/'.self::ID.'/2/approve"]//input[@name="confirm" and @required]'));
        $this->assertSame(1, self::nodes($show, '//form[@action="http://127.0.0.1/admin/photos/'.self::ID.'/2/remove"]//button[contains(@class, "danger")]'));
        $pick = new Pick('2026-11-04', 'picked', self::owned(), 12.5, [], null);
        $today = $this->page('/admin/today', 'admin.today', ['day' => '2026-11-04', 'pick' => $pick, 'candidates' => [['paste' => self::owned(['id' => 'Cand00000001']), 'score' => 9.4]], 'audit' => []], $staff);
        self::assertSafe($today);
        $this->assertSame(1, self::nodes($today, '//form[@action="http://127.0.0.1/admin/today/veto"]'));
        $this->assertStringContainsString('score 13', $today);
        $this->assertSame(0, self::nodes($today, '//a[contains(@class, "nm-c-sky")]'));
        $crew = $this->page('/admin/crews/ink', 'admin.crews.show', ['crew' => self::crew(), 'owner' => self::elite(), 'admins' => [], 'reports' => 2, 'audit' => [], 'isAdmin' => true], $staff);
        self::assertSafe($crew);
        foreach (['reset-name', 'reset-tag', 'hide', 'remove'] as $action) {
            $this->assertSame(1, self::nodes($crew, '//form[@action="http://127.0.0.1/admin/crews/ink/'.$action.'"]//input[@name="reason" and @required]'), $action);
        }
        $this->assertSame(1, self::nodes($crew, '//a[@href="http://127.0.0.1/admin/users/zoe_writes" and @class="nm"]'));
    }

    public function test_account_settings_offer_name_styles_by_rank_and_explain_the_lock(): void
    {
        $style = ['colour' => 'lagoon', 'effect' => 'shimmer', 'colours' => ['ember', 'lagoon', '"><x'], 'effects' => ['none', 'glow', 'shimmer'], 'locked' => false];
        $partial = $this->page('/account', 'account.partials.name-style', ['style' => $style], self::user('user', 'zoe_writes'));
        $this->assertSame(['default', 'ember', 'lagoon (two colours)'], self::texts($partial, '//select[@name="colour" and @data-style-preview="colour"]/option'));
        $this->assertSame(1, self::nodes($partial, '//option[@value="lagoon" and @selected]'));
        $this->assertSame(['none', 'glow', 'shimmer'], self::texts($partial, '//select[@name="effect" and @data-style-preview="effect"]/option'));
        $locked = $this->page('/account', 'account.partials.name-style', ['style' => ['colour' => null, 'effect' => 'none', 'colours' => [], 'effects' => [], 'locked' => true]], self::user('user', 'zoe_writes'));
        $this->assertSame('', trim($this->page('/account', 'account.partials.name-style', ['style' => $style], self::user('moderator', 'qa_moderator'))));
        $this->assertStringContainsString('name colours and effects come with the rich and elite ranks.', $locked);
        $this->assertSame(0, self::nodes($locked, '//select'));
    }
}
