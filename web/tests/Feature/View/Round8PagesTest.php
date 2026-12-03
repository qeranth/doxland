<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\ModGroup;
use App\Core\Data\Notification;
use App\Core\Data\Page;
use App\Core\Data\UserRef;
use App\Support\Nav\Envelope;
use App\Support\Nav\Nav;
use App\View\Groups;
use App\View\NavEnvelope;
use App\View\PageModules;
use App\View\Shell;
use Illuminate\Http\Request;
use InvalidArgumentException;
use Symfony\Component\HttpKernel\Exception\HttpException;
use Symfony\Component\HttpKernel\Exception\NotFoundHttpException;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class Round8PagesTest extends TestCase
{
    use RendersPages;

    private const HOSTILE = '"><script>alert(1)</script><img src=x onerror=y>';

    private const GID = 'AbCdEfGhIjKlMnOpQrStUw';

    private const ME = '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a5b';

    private const FRAGMENT = ['doxland.nav' => 'navigate'];

    private static function ref(string $username = 'zoe_writes', ?string $rank = 'elite', ?string $crew = 'ink'): UserRef
    {
        return UserRef::fromArray(['username' => $username, 'rank' => $rank, 'role' => 'user', 'style' => null, 'crew' => $crew === null ? null : ['tag' => $crew]]);
    }

    /**
     * @param  array<string, mixed>  $overrides
     * @return array<string, mixed>
     */
    private static function group(array $overrides = []): array
    {
        return array_replace(['gid' => self::GID, 'family' => 'group', 'crew_tag' => null, 'role' => 'member', 'state' => 'member', 'members' => 12, 'epoch' => 4,
            'state_version' => 2, 'unread' => true, 'muted' => false, 'rotation_due' => false, 'activity_minute' => '2026-11-04T11:00:00Z', 'log_head' => 'x', 'next_seq' => 9, 'devices_version' => 1], $overrides);
    }

    private static function assertSafe(string $html): void
    {
        self::assertStringNotContainsString('<script>alert(1)', $html);
        self::assertStringNotContainsString('<img src=x', $html);
    }

    /** @return array<string, mixed> */
    private static function archive(): array
    {
        return ['page' => new Page([], null), 'isFirst' => true, 'next' => null, 'kind' => null,
            'kindFilter' => [['kind' => 'all', 'url' => 'http://127.0.0.1/archive', 'current' => true]]];
    }

    /** @return array{v: int, status: int, url: string, title: string, lang: string, dir: string, head: array<mixed>, shell: array<mixed>, page: array<mixed>, main: string} */
    private static function envelope(string $body): array
    {
        $decoded = Envelope::parse($body);
        self::assertNotNull($decoded, $body);
        self::assertIsInt($decoded['v']);
        self::assertIsInt($decoded['status']);
        self::assertIsString($decoded['url']);
        self::assertIsString($decoded['title']);
        self::assertIsString($decoded['lang']);
        self::assertIsString($decoded['dir']);
        self::assertIsArray($decoded['head']);
        self::assertIsArray($decoded['shell']);
        self::assertIsArray($decoded['page']);
        self::assertIsString($decoded['main']);

        return ['v' => $decoded['v'], 'status' => $decoded['status'], 'url' => $decoded['url'], 'title' => $decoded['title'], 'lang' => $decoded['lang'], 'dir' => $decoded['dir'],
            'head' => $decoded['head'], 'shell' => $decoded['shell'], 'page' => $decoded['page'], 'main' => $decoded['main']];
    }

    private static function line(string $key): string
    {
        $line = __($key);
        self::assertIsString($line, $key);

        return $line;
    }

    /** @return list<array{title: string, paragraphs?: list<string>, items: list<string>}> */
    private static function sections(): array
    {
        $sections = [];
        $raw = __('public.rules.sections');
        self::assertIsArray($raw);
        foreach ($raw as $section) {
            self::assertIsArray($section);
            self::assertIsString($section['title']);
            $items = $section['items'] ?? [];
            self::assertIsArray($items);
            $sections[] = ['title' => $section['title'], 'items' => array_values(array_filter($items, is_string(...)))];
        }

        return $sections;
    }

    public function test_a_fragment_request_renders_only_the_strict_envelope_without_the_shell(): void
    {
        $body = $this->page('/archive', 'archive', self::archive(), attributes: self::FRAGMENT);
        $this->assertStringStartsWith('{"v":1,"status":200,"url":"/archive",', $body);
        $envelope = self::envelope($body);
        $this->assertSame(Envelope::MEMBERS, array_keys($envelope));
        $this->assertSame('compact', $envelope['shell']['head']);
        $this->assertSame('browse', $envelope['shell']['section']);
        $this->assertSame('guest', $envelope['shell']['session']);
        $this->assertSame('guest', $envelope['shell']['role']);
        $this->assertSame('browse', $envelope['page']['tabs']);
        $this->assertSame([], $envelope['page']['modules']);
        $this->assertSame(['robots' => null, 'canonical' => null, 'og' => null], $envelope['head']);
        $main = $envelope['main'];
        $this->assertStringNotContainsString('<header', $main);
        $this->assertStringNotContainsString('<footer', $main);
        $this->assertStringNotContainsString('nonce=', $main);
        $this->assertStringNotContainsString('csrf-token', $main);
        $this->assertStringNotContainsString('doxland-i18n', $main);
        $this->assertStringContainsString('<nav class="tabs tabs-n3 browse-tabs" aria-label="browse"  data-tabs="browse" >', $main);
    }

    public function test_fragments_carry_modules_robots_and_error_statuses_and_unknown_statuses_stay_full_pages(): void
    {
        $search = self::envelope($this->page('/search', 'search.form', ['query' => '', 'kind' => null], attributes: self::FRAGMENT));
        $this->assertSame('search', $search['shell']['section']);
        $missing = self::envelope($this->page('/nowhere', 'errors.404', ['exception' => new NotFoundHttpException], attributes: self::FRAGMENT));
        $this->assertSame(404, $missing['status']);
        $this->assertSame('full', $missing['shell']['head']);
        $this->assertSame('noindex, nofollow', $missing['head']['robots']);
        $broken = $this->page('/nowhere', 'errors.500', ['exception' => new HttpException(500)], attributes: self::FRAGMENT);
        $this->assertStringStartsWith('<!DOCTYPE html>', $broken);
        $rules = self::envelope($this->page('/rules', 'pages.rules', [], attributes: self::FRAGMENT));
        $this->assertSame('rules - doxland', $rules['title']);
        $this->assertNull($rules['shell']['section']);
    }

    public function test_the_envelope_maps_robots_and_refuses_what_the_protocol_cannot_carry(): void
    {
        $shell = new Shell(true, 'compact', null, null, 'guest', null, null, 'guest', null, 0, null, 'classic', str_repeat('a', 64));
        $json = NavEnvelope::render($shell, 200, '/p/x', 'a &amp; b - doxland', 'en', 'ltr', 'noindex, follow', null, null, ['paste-view'], 'public', null, null, '<p>x</p>');
        $this->assertNotNull($json);
        $envelope = self::envelope($json);
        $this->assertSame('noindex', $envelope['head']['robots']);
        $this->assertSame(['paste-view'], $envelope['page']['modules']);
        $this->assertNull(NavEnvelope::render($shell, 500, '/p/x', 'x', 'en', 'ltr', null, null, null, [], 'public', null, null, ''));
        $noAssets = new Shell(true, 'compact', null, null, 'guest', null, null, 'guest', null, 0, null, 'classic', null);
        $this->assertNull(NavEnvelope::render($noAssets, 200, '/p/x', 'x', 'en', 'ltr', null, null, null, [], 'public', null, null, ''));
        $this->assertNull(NavEnvelope::render($shell, 200, '/p/x', 'x', 'en', 'ltr', null, null, null, [], 'public', null, null, str_repeat('a', Envelope::MAX_MAIN_BYTES + 1)));
        $this->assertSame(['paste-view', 'groups'], PageModules::parse('paste-view, groups'));
        $this->assertSame(['resources/ts/pages/crew.ts'], PageModules::entries(['crew']));
        $this->expectException(InvalidArgumentException::class);
        PageModules::parse('paste-view,"><script>');
    }

    public function test_the_shell_marks_the_section_box_the_engine_hooks_and_stays_off_on_the_admin_panel(): void
    {
        $html = $this->page('/archive', 'archive', self::archive());
        $this->assertSame(['browse'], self::texts($html, '//nav[@class="nav-main"]/@data-box'));
        $this->assertSame(1, self::nodes($html, '//html[@data-nav="off" and @data-role="guest" and not(@data-rank)]'));
        $this->assertSame(1, self::nodes($html, '//meta[@name="doxland-assets" and string-length(@content)=64]'));
        $this->assertSame(0, self::nodes($html, '//meta[@name="doxland-session"]'));
        $this->assertSame(1, self::nodes($html, '//main[@id="main" and @data-modules="" and @data-class and @data-tabs="browse"]'));
        $this->assertSame(1, self::nodes($html, '//template[@id="doxland-head-full"]'));
        $this->assertSame(1, self::nodes($html, '//template[@id="doxland-head-compact"]'));
        $this->assertStringContainsString('<div class="navs" data-head-navs></div></template>', $html);
        $other = $this->page('/tos', 'pages.tos', []);
        $this->assertSame(['new'], self::texts($other, '//nav[@class="nav-main"]/@data-box'));
        $this->assertSame([], self::texts($other, '//header//a[@aria-current="page"]'));
        $this->assertFalse(Shell::of(Request::create('/admin'), true, 'admin.groups', null, 0, 'classic')->nav);
        $this->assertTrue(Shell::outside('admin'));
        $this->assertFalse(Shell::outside('groups.show'));
        $this->assertSame(['login', 'inbox', 'me', null], [Shell::of(Request::create('/'), true, 'login', null, 0, 'classic')->account, Nav::account('inbox'), Nav::account('account.friends'), Nav::account('rules')]);
    }

    public function test_signed_in_documents_name_the_session_and_the_account_for_the_device_keeper(): void
    {
        $guest = $this->page('/rules', 'pages.rules', []);
        $this->assertSame(0, self::nodes($guest, '//meta[@name="doxland-user" or @name="doxland-session"]'));
        $member = self::user('user', 'ayla_dev');
        $member->forceFill(['id' => '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a78']);
        $html = $this->page('/rules', 'pages.rules', [], $member);
        $this->assertSame(1, self::nodes($html, '//meta[@name="doxland-session" and string-length(@content)=43]'));
        $this->assertSame(['0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a78'], self::texts($html, '//meta[@name="doxland-user"]/@content'));
        $this->assertSame(1, self::nodes($html, '//html[@data-nav="off" and @data-role="user"]'));
        $this->assertNull(Shell::of(Request::create('/'), true, 'rules', null, 0, 'classic', '0199a2b4-1c3d-7e5f-8a9b-0c1d2e3f4a78')->user);
        $this->assertNull(Shell::of(Request::create('/'), true, 'rules', null, 0, 'classic', '"><x')->user);
    }

    public function test_native_forms_are_marked_and_user_content_is_never_intercepted(): void
    {
        $html = (string) $this->get('/language')->assertOk()->getContent();
        $this->assertSame(27, self::nodes($html, '//form[@action="http://127.0.0.1/language" and @data-nav="reload"]'));
        $this->assertSame(0, self::nodes($html, '//form[@action="http://127.0.0.1/language" and not(@data-nav="reload")]'));
        $profile = $this->page('/u/zoe_writes/friends', 'user.friends', ['username' => 'zoe_writes', 'items' => [['user' => self::ref(), 'since_day' => '2026-11-01']], 'next' => null, 'isFirst' => true]);
        $this->assertSame(1, self::nodes($profile, '//a[@data-prefetch and @href="http://127.0.0.1/u/zoe_writes"]'));
    }

    public function test_rules_terms_and_privacy_render_from_lang_only(): void
    {
        $rules = $this->page('/rules', 'pages.rules', []);
        $sections = self::sections();
        $this->assertSame(array_column($sections, 'title'), self::texts($rules, '//div[@class="page"]/h3'));
        $this->assertSame(__('public.rules.short'), self::texts($rules, '//section[@class="in-short"]//li'));
        $this->assertStringContainsString(e($sections[3]['items'][1]), $rules);
        $terms = $this->page('/tos', 'pages.tos', []);
        $this->assertSame($sections[0]['items'], array_slice(self::texts($terms, '//div[@class="page"]/ul/li'), 0, 8));
        $this->assertSame(1, self::nodes($terms, '//div[@class="page"]//a[@href="http://127.0.0.1/rules"]'));
        $this->assertContains('responsibility', self::texts($terms, '//div[@class="page"]/h3'));
        $privacy = $this->page('/privacy', 'pages.privacy', []);
        $this->assertStringContainsString(e(self::line('public.legal.privacy.friends')), $privacy);
        $this->assertStringContainsString(e(self::line('public.legal.privacy.navigation')), $privacy);
        $tr = $this->page('/rules', 'pages.rules', [], locale: 'tr');
        $this->assertStringContainsString('<h2>kurallar</h2>', $tr);
    }

    public function test_friend_lists_offer_each_action_as_a_form_and_say_who_can_see_them(): void
    {
        $user = self::user('user', 'ayla_dev');
        $friends = $this->page('/friends', 'community.friends.index', ['items' => [['user' => self::ref(), 'since_day' => '2026-11-01'], ['user' => 'not a ref', 'since_day' => '2026-11-01']], 'next' => 'http://127.0.0.1/friends/after/'.str_repeat('a', 20), 'isFirst' => true, 'counts' => ['requests' => 2], 'visibility' => 'me'], $user);
        $this->assertSame(['[ friends ]', '[ requests 2 ]', '[ sent ]'], self::texts($friends, '//nav[@data-tabs="friends"]//a'));
        $this->assertSame(['friends'], self::texts($friends, '//main/@data-tabs'));
        $this->assertSame(1, self::nodes($friends, '//div[@data-friends="friends"]/ol/li'));
        $this->assertSame(1, self::nodes($friends, '//a[@href="http://127.0.0.1/messages/zoe_writes"]'));
        $this->assertSame(1, self::nodes($friends, '//form[@action="http://127.0.0.1/friends/zoe_writes/remove"]/input[@name="confirm" and @value="1"]/following-sibling::input[@name="back"] | //form[@action="http://127.0.0.1/friends/zoe_writes/remove"]/input[@name="back" and @value="friends"]'));
        $this->assertSame(1, self::nodes($friends, '//button[@data-confirm="remove zoe_writes from your friends? they are not told."]'));
        $this->assertSame(1, self::nodes($friends, '//form[@action="http://127.0.0.1/u/zoe_writes/block"]'));
        $this->assertStringContainsString('your friends are visible to: only me', $friends);
        $this->assertSame(1, self::nodes($friends, '//a[@href="http://127.0.0.1/account/friends"]'));
        $requests = $this->page('/friends/requests', 'community.friends.requests', ['items' => [['user' => self::ref(), 'created_day' => '2026-11-02']], 'next' => null, 'isFirst' => true, 'counts' => ['requests' => 1]], $user);
        $this->assertSame(1, self::nodes($requests, '//form[@action="http://127.0.0.1/friends/zoe_writes/accept"]/input[@name="back" and @value="friends.requests"]'));
        $this->assertSame(1, self::nodes($requests, '//form[@action="http://127.0.0.1/friends/zoe_writes/decline"]'));
        $sent = $this->page('/friends/sent', 'community.friends.sent', ['items' => [], 'next' => null, 'isFirst' => true, 'counts' => ['requests' => 0]], $user);
        $this->assertStringContainsString(self::line('community.friends.sent_empty'), $sent);
        $this->assertSame(['[ friends ]', '[ requests ]', '[ sent ]'], self::texts($sent, '//nav[@data-tabs="friends"]//a'));
        $theirs = $this->page('/u/zoe_writes/friends', 'user.friends', ['username' => self::HOSTILE, 'items' => [], 'next' => null, 'isFirst' => true], $user);
        self::assertSafe($theirs);
        $this->assertStringContainsString(self::line('community.friends.list_empty'), $theirs);
    }

    public function test_the_profile_friend_action_keeps_one_width_across_its_four_labels(): void
    {
        foreach (['none' => 'add friend', 'sent' => 'request sent v', 'received' => 'accept friend request', 'friends' => 'friends v'] as $state => $label) {
            $box = $this->friendBox(['state' => $state, 'can_request' => $state === 'none']);
            $this->assertSame([$state], self::texts($box, '//div[@data-friends-box]/@data-state'));
            $this->assertSame(4, self::nodes($box, '//*[@data-friend-state="'.$state.'" and not(@hidden)]//span[@class="w-set"][1]/span'));
            $this->assertSame(['[ '.$label.' ]'], self::texts($box, '//*[@data-friend-state="'.$state.'" and not(@hidden)]//span[@class="w-set"][1]/span[not(@aria-hidden)]'));
            $this->assertSame(3, self::nodes($box, '//*[@data-friend-state and @hidden]'));
        }
        $this->assertSame(1, self::nodes($this->friendBox(['state' => 'none', 'can_request' => true]), '//form[@action="http://127.0.0.1/friends/zoe_writes/request"]/input[@name="back" and @value="user.show"]'));
        $this->assertSame(1, self::nodes($this->friendBox(['state' => 'sent', 'can_request' => false]), '//form[@action="http://127.0.0.1/friends/zoe_writes/cancel" and not(ancestor::*[@hidden])]'));
        $this->assertSame(0, self::nodes($this->friendBox(['state' => 'none', 'can_request' => false]), '//div[@data-friends-box]'));
    }

    /** @param array{state: string, can_request: bool} $friend */
    private function friendBox(array $friend): string
    {
        return view('user.partials.friend', ['friend' => $friend, 'friendUser' => 'zoe_writes'])->render();
    }

    public function test_friend_settings_offer_three_radio_groups_with_safe_defaults(): void
    {
        $html = $this->page('/account/friends', 'account.friends', ['settings' => ['requests' => 'bogus', 'list' => 'everyone', 'group_adds' => false]], self::user('user', 'ayla_dev'));
        $this->assertSame(1, self::nodes($html, '//input[@name="requests" and @value="everyone" and @checked]'));
        $this->assertSame(1, self::nodes($html, '//input[@name="list" and @value="everyone" and @checked]'));
        $this->assertSame(1, self::nodes($html, '//input[@name="group_adds" and @value="off" and @checked]'));
        $this->assertSame(8, self::nodes($html, '//form[@action="http://127.0.0.1/account/friends"]//input[@type="radio"]'));
        $this->assertSame(['account'], self::texts($html, '//main/@data-tabs'));
    }

    public function test_group_pages_render_only_placeholders_for_encrypted_names_and_drop_malformed_ids(): void
    {
        $user = self::user('user', 'ayla_dev');
        $list = $this->page('/groups', 'community.groups.index', ['groups' => [self::group(), self::group(['gid' => self::HOSTILE]), self::group(['gid' => 'CrEwChAtIdAbCdEfGhIjKl', 'family' => 'crew', 'crew_tag' => 'ink', 'unread' => false])], 'invites' => 1, 'next' => null, 'isFirst' => true, 'me' => self::ME], $user);
        self::assertSafe($list);
        $this->assertSame(2, self::nodes($list, '//li[@data-group-row]'));
        $this->assertSame(1, self::nodes($list, '//a[@href="http://127.0.0.1/groups/'.self::GID.'"]//bdi[@data-group-name and text()="encrypted group"]'));
        $this->assertSame(1, self::nodes($list, '//a[@href="http://127.0.0.1/crew/ink/chat"]//span[@class="crew-tag" and text()="<INK>"]'));
        $this->assertSame(['crew chat'], self::texts($list, '//a[@href="http://127.0.0.1/crew/ink/chat"]/bdi'));
        $this->assertSame(['[ groups ]', '[ invitations 1 ]'], self::texts($list, '//nav[@data-tabs="groups"]//a'));
        $this->assertSame(1, self::nodes($list, '//div[@data-groups="list" and @data-me="'.self::ME.'" and @data-api="http://127.0.0.1/j/dm"]'));
        $this->assertSame(['groups'], self::texts($list, '//main/@data-modules'));
        $this->assertSame(1, self::nodes($list, '//a[contains(@class, "primary") and @href="http://127.0.0.1/groups/new"]'));
        $new = $this->page('/groups/new', 'community.groups.new', ['friends' => [self::ref(), self::ref('mert_codes', 'rich', null)], 'tooNew' => true, 'me' => self::ME], $user);
        $this->assertSame(0, self::nodes($new, '//form[@data-group-create]//*[@name]'));
        $this->assertSame(2, self::nodes($new, '//form[@data-group-create]//input[@type="checkbox" and @data-group-friend]'));
        $this->assertStringContainsString(self::line('community.groups.too_new'), $new);
        $this->assertStringContainsString(self::line('community.groups.e2e_note'), $new);
        $this->assertSame(1, self::nodes($new, '//main//a[@href="http://127.0.0.1/rules"]'));
        $invites = $this->page('/groups/invites', 'community.groups.invites', ['invites' => [self::group(['state' => 'invited'])], 'next' => null, 'me' => self::ME], $user);
        $this->assertSame(1, self::nodes($invites, '//button[@data-group-join="'.self::GID.'"]//span[@class="w-set"]'));
        $this->assertSame(1, self::nodes($invites, '//input[@type="checkbox" and @data-group-never="'.self::GID.'"]'));
        $this->assertSame(1, self::nodes($invites, '//p[@class="m"]/bdi[1][not(@data-group-inviter)]/following-sibling::bdi[@data-group-inviter and @hidden]'));
    }

    public function test_the_group_chat_carries_the_group_hooks_states_and_the_shared_composer(): void
    {
        $user = self::user('user', 'ayla_dev');
        $chat = $this->page('/groups/'.self::GID, 'community.groups.show', ['group' => self::group(['role' => 'owner']), 'viewer' => ['role' => 'owner', 'can_manage' => true], 'me' => self::ME], $user);
        $this->assertSame(1, self::nodes($chat, '//div[@data-group and @data-gid="'.self::GID.'" and @data-family="group" and @data-role="owner" and @data-epoch="4" and @data-state-version="2"]'));
        $this->assertSame(1, self::nodes($chat, '//ol[@data-group-thread and @data-user-content]'));
        $this->assertSame(1, self::nodes($chat, '//form[@data-dm-compose]//textarea[@data-dm-text and not(@name)]'));
        $this->assertSame(['[ send ]', '[ sending… ]', '[ sent ]'], self::texts($chat, '//button[@data-dm-send]/span[@class="w-set"]/span'));
        $this->assertSame(1, self::nodes($chat, '//button[@data-dm-send]/span[@class="w-set"]/span[@data-send-label="send" and not(@aria-hidden)]'));
        $this->assertSame(1, self::nodes($chat, '//button[@data-dm-send and @disabled]'));
        $this->assertSame(11, self::nodes($chat, '//p[@data-dm-line and @hidden and @role="status"]'));
        $this->assertSame(1, self::nodes($chat, '//a[@href="http://127.0.0.1/groups/'.self::GID.'/settings#ownership"]/span[@class="sub"]'));
        $this->assertSame(0, self::nodes($chat, '//button[@data-group-leave]'));
        $words = self::texts($chat, '//script[@id="doxland-group-words" and @type="application/json" and not(@nonce)]');
        $this->assertCount(1, $words);
        $decoded = json_decode($words[0], true, 4, JSON_THROW_ON_ERROR);
        $this->assertIsArray($decoded);
        $this->assertSame(Groups::WORDS, array_keys($decoded));
        $this->assertStringNotContainsString(' nonce=', self::between($chat, '<main', '</main>'));
        $member = $this->page('/groups/'.self::GID, 'community.groups.show', ['group' => self::group(['muted' => true]), 'viewer' => ['role' => 'member', 'can_manage' => false], 'me' => self::ME], $user);
        $this->assertSame(1, self::nodes($member, '//button[@data-group-leave and @data-confirm]'));
        $this->assertSame(0, self::nodes($member, '//a[contains(@href, "/settings")]'));
        $this->assertSame(1, self::nodes($member, '//form[@action="http://127.0.0.1/groups/'.self::GID.'/unmute"]'));
        $gone = $this->page('/groups/'.self::GID, 'community.groups.show', ['group' => self::group(['gid' => 'bad']), 'viewer' => [], 'me' => self::ME], $user);
        $this->assertStringContainsString(self::line('community.groups.deleted'), $gone);
    }

    public function test_group_members_settings_and_report_offer_only_what_the_role_allows(): void
    {
        $user = self::user('user', 'ayla_dev');
        $members = [['user' => self::ref('ayla_dev', null, null), 'role' => 'owner', 'state' => 'member', 'joined_day' => '2026-11-01'], ['user' => self::ref(), 'role' => 'member', 'state' => 'member', 'joined_day' => '2026-11-02'], ['user' => self::ref('deniz_ops', null, null), 'role' => 'member', 'state' => 'invited', 'joined_day' => '2026-11-03']];
        $owner = $this->page('/groups/'.self::GID.'/members', 'community.groups.members', ['group' => self::group(['role' => 'owner']), 'members' => $members, 'friends' => [self::ref('mert_codes', 'rich', null)], 'next' => null, 'me' => self::ME], $user);
        $this->assertSame(2, self::nodes($owner, '//li[@data-member]'));
        $this->assertSame(1, self::nodes($owner, '//button[@data-group-remove="zoe_writes" and @data-confirm]'));
        $this->assertSame(1, self::nodes($owner, '//button[@data-group-transfer="zoe_writes"]'));
        $this->assertSame(1, self::nodes($owner, '//button[@data-group-add="mert_codes"]//span[@class="w-set"]'));
        $this->assertSame(1, self::nodes($owner, '//button[@data-group-cancel="deniz_ops"]'));
        $this->assertSame(0, self::nodes($owner, '//form[@data-group-invite]//*[@name]'));
        $plain = $this->page('/groups/'.self::GID.'/members', 'community.groups.members', ['group' => self::group(), 'members' => $members, 'friends' => [], 'next' => null, 'me' => self::ME], $user);
        $this->assertSame(0, self::nodes($plain, '//button[@data-group-remove]'));
        $this->assertSame(['zoe_writes'], self::texts($plain, '//li[@data-member]/div[contains(@class, "js-only")]/button[@data-member-safety]/@data-user'));
        $this->assertSame(0, self::nodes($plain, '//form[@data-group-invite]'));
        $settings = $this->page('/groups/'.self::GID.'/settings', 'community.groups.settings', ['group' => self::group(['role' => 'owner']), 'viewer' => ['role' => 'owner', 'can_manage' => true], 'me' => self::ME], $user);
        $this->assertSame(1, self::nodes($settings, '//h3[@id="ownership"]'));
        $this->assertSame(1, self::nodes($settings, '//button[@data-group-delete and contains(@class, "danger")]'));
        $this->assertSame(0, self::nodes($settings, '//form[@data-group-edit]//*[@name]'));
        $report = $this->page('/groups/'.self::GID.'/report', 'community.groups.report', ['group' => self::group(), 'viewer' => [], 'reasons' => Groups::REPORT_REASONS, 'me' => self::ME], $user);
        $this->assertSame(Groups::REPORT_REASONS, self::texts($report, '//input[@name="reason"]/@value'));
        $this->assertSame(1, self::nodes($report, '//input[@type="checkbox" and @data-group-report-state]'));
        $this->assertStringContainsString(e(self::line('community.groups.report_proof')), $report);
    }

    public function test_the_crew_chat_is_a_crew_tab_with_the_crew_family_and_both_modules(): void
    {
        $crew = ['id' => self::ME, 'tag' => 'ink', 'name' => 'Ink', 'description' => '', 'members' => 3, 'created_at' => null, 'join_policy' => 'anyone', 'state' => 'active', 'text_state' => 'clear'];
        $html = $this->page('/crew/ink/chat', 'crew.chat', ['crew' => $crew, 'viewer' => ['role' => 'owner', 'epoch' => 1], 'group' => self::group(['family' => 'crew', 'crew_tag' => 'ink', 'role' => 'owner'])], self::user('user', 'ayla_dev'));
        $this->assertSame(['[ pastes ]', '[ members ]', '[ chat ]'], self::texts($html, '//nav[@data-tabs="crew"]//a'));
        $this->assertSame(['[ chat ]'], self::texts($html, '//nav[@data-tabs="crew"]//a[@aria-current="page"]'));
        $this->assertSame(1, self::nodes($html, '//div[@data-group and @data-family="crew" and @data-tag="ink"]'));
        $this->assertSame(['crew,groups'], self::texts($html, '//main/@data-modules'));
        $this->assertStringContainsString(self::line('community.crews.chat_history'), $html);
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/crew/ink/settings#ownership"]/span[@class="sub"]'));
        $this->assertSame(2, self::nodes($html, '//p[@data-crew-line and @hidden]'));
    }

    public function test_bracketed_links_inside_new_sentences_never_break_inside_their_brackets(): void
    {
        $user = self::user('user', 'ayla_dev');
        $crew = ['id' => self::ME, 'tag' => 'ink', 'name' => 'Ink', 'description' => '', 'members' => 3, 'created_at' => null, 'join_policy' => 'anyone', 'state' => 'active', 'text_state' => 'clear'];
        $owner = $this->page('/account/crew', 'account.crew', ['crew' => $crew, 'viewer' => ['role' => 'owner'], 'invites' => [], 'request' => null], $user);
        $this->assertSame(['[ transfer ownership ]'], self::texts($owner, '//p[@class="meta"]/a[@class="nowrap" and @href="http://127.0.0.1/crew/ink/settings#ownership"]'));
        $member = $this->page('/account/crew', 'account.crew', ['crew' => $crew, 'viewer' => ['role' => 'member'], 'invites' => [], 'request' => null], $user);
        $this->assertSame(1, self::nodes($member, '//form[@action="http://127.0.0.1/crew/ink/leave"]/button[@data-confirm]'));
        $report = $this->page('/messages/zoe_writes/report', 'community.messages.report', ['with' => self::ref(), 'withId' => self::ME, 'me' => self::ME, 'conv' => ['id' => self::ME, 'state' => 'open', 'muted' => false, 'mine' => false], 'reasons' => ['harassment', 'spam', 'illegal', 'other']], $user);
        $this->assertSame(['[ what is not allowed ]'], self::texts($report, '//p[@class="hint"]/a[@class="nowrap" and @href="http://127.0.0.1/rules"]'));
        $friends = $this->page('/friends', 'community.friends.index', ['items' => [], 'next' => null, 'isFirst' => true, 'counts' => ['requests' => 0], 'visibility' => 'friends'], $user);
        $this->assertSame(['[ change ]'], self::texts($friends, '//p[@class="meta"]/a[@class="nowrap" and @href="http://127.0.0.1/account/friends"]'));
    }

    public function test_the_conversation_page_has_a_calm_page_for_every_account_that_cannot_be_written(): void
    {
        $user = self::user('user', 'ayla_dev');
        $cannot = $this->page('/messages/zoe_writes', 'community.messages.show', ['state' => 'cannot', 'username' => 'zoe_writes', 'with' => null, 'withId' => null, 'me' => self::ME, 'conv' => null, 'canSend' => false], $user);
        $this->assertSame(1, self::nodes($cannot, '//div[@data-messages and @data-state="cannot"]/h2/bdi[text()="zoe_writes"]'));
        $this->assertSame(0, self::nodes($cannot, '//main//a[@href="http://127.0.0.1/u/zoe_writes"]'));
        $this->assertStringContainsString(e("you can't send messages to zoe_writes."), $cannot);
        $this->assertSame(['[ <- messages ]'], self::texts($cannot, '//main//a[@href="http://127.0.0.1/messages"]'));
        $this->assertSame([''], self::texts($cannot, '//main/@data-modules'));
        $hostile = $this->page('/messages/zoe_writes', 'community.messages.show', ['state' => 'nonsense', 'username' => self::HOSTILE, 'with' => self::ref(), 'withId' => null, 'me' => self::ME, 'conv' => null, 'canSend' => true], $user);
        self::assertSafe($hostile);
        $this->assertSame(1, self::nodes($hostile, '//div[@data-state="cannot"]'));
        $waiting = $this->page('/messages/zoe_writes', 'community.messages.show', ['state' => 'waiting', 'username' => 'zoe_writes', 'with' => self::ref(), 'withId' => self::ME, 'me' => self::ME, 'conv' => null, 'canSend' => true], $user);
        $this->assertSame(['zoe_writes has not switched on messages yet. what you write waits on this device and is sent when they do.', 'photos can be sent once zoe_writes has switched on messages.'], self::texts($waiting, '//p[@data-dm-line and not(@hidden)]'));
        $this->assertSame(1, self::nodes($waiting, '//button[@data-dm-photos and @disabled and @aria-describedby="dm-photos-later"]'));
        $this->assertSame(1, self::nodes($waiting, '//form[@data-dm-compose and @data-queued="waiting for zoe_writes" and @data-left=":count characters left" and @data-left-single=":count character left"]'));
        $this->assertSame(1, self::nodes($waiting, '//p[@data-dm-line="too_fast" and contains(text(), ":seconds")]'));
        $closed = $this->page('/messages/zoe_writes', 'community.messages.show', ['state' => 'closed', 'username' => 'zoe_writes', 'with' => self::ref(), 'withId' => self::ME, 'me' => self::ME, 'conv' => ['id' => self::ME, 'state' => 'closed', 'muted' => false, 'mine' => false], 'canSend' => false], $user);
        $this->assertStringContainsString(self::line('community.messages.closed'), $closed);
        $this->assertSame(0, self::nodes($closed, '//form[@data-dm-compose]'));
    }

    public function test_the_inbox_offers_friend_and_group_actions_and_counts_groups_with_messages(): void
    {
        $note = static fn (string $type, array $extra = []): Notification => Notification::fromArray(array_replace([
            'id' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a5'.mb_strlen($type) % 10, 'type' => $type, 'created_at' => '2026-11-03T09:00:00Z', 'updated_at' => '2026-11-03T09:00:00Z',
            'read' => false, 'count' => 1, 'actor' => ['user_id' => self::ME, 'username' => 'mert_codes', 'rank' => null],
            'paste' => null, 'comment_id' => null, 'codes' => null, 'threshold' => null, 'badge' => null, 'contest' => null, 'event' => null,
        ], $extra));
        $html = $this->page('/inbox', 'community.inbox', ['items' => [$note('friend_request'), $note('group_invite', ['id' => '0199a2c1-1c3d-7e5f-8a9b-0c1d2e3f4a60'])], 'unreadAtLoad' => [], 'next' => null, 'messagesUnread' => 2, 'groupsUnread' => 1], self::user('user', 'ayla_dev'));
        $this->assertSame(1, self::nodes($html, '//form[@action="http://127.0.0.1/friends/mert_codes/accept"]/input[@name="back" and @value="inbox"]'));
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/groups/invites" and contains(text(), "open invitations")]'));
        $this->assertSame(1, self::nodes($html, '//a[@class="cm-inbox-link" and @href="http://127.0.0.1/friends/requests"]'));
        $this->assertStringContainsString('2 unread conversations · 1 group with new messages', $html);
        $this->assertSame(1, self::nodes($html, '//p[@class="cm-messages"]/a[@href="http://127.0.0.1/groups"]'));
    }

    public function test_staff_see_groups_without_names_and_crews_with_filters(): void
    {
        $staff = self::user('admin', 'qa_admin');
        $group = ModGroup::fromArray(['gid' => self::GID, 'family' => 'crew', 'crew_tag' => 'ink', 'state' => 'active', 'members' => 4, 'created_day' => '2026-11-01', 'reports_open' => 2, 'messages_per_day' => array_fill(0, 30, 3)]);
        $list = $this->page('/admin/groups', 'admin.groups.index', ['items' => [$group, 'junk'], 'next' => null, 'isAdmin' => true], $staff);
        $this->assertSame(1, self::nodes($list, '//a[@href="http://127.0.0.1/admin/groups/'.self::GID.'"]'));
        $this->assertStringContainsString('crew chat &lt;INK&gt;', $list);
        $this->assertSame(0, self::nodes($list, '//html[@data-nav]'));
        $show = $this->page('/admin/groups/'.self::GID, 'admin.groups.show', ['group' => $group, 'reports' => [], 'reporters' => [], 'audit' => [], 'isAdmin' => true], $staff);
        $this->assertSame(1, self::nodes($show, '//form[@action="http://127.0.0.1/admin/groups/'.self::GID.'/close"]//input[@name="reason"]'));
        $this->assertStringContainsString(self::line('admin.groups.no_reports'), $show);
        $crews = $this->page('/admin/crews/status/held', 'admin.crews.index', ['items' => [], 'status' => 'held', 'prefix' => null, 'next' => null, 'query' => '', 'isAdmin' => true], $staff);
        $this->assertSame(['[ all ]', '[ name held ]', '[ hidden ]', '[ reported ]'], self::texts($crews, '//nav[@class="panel-filter"]//a'));
        $this->assertSame(['[ name held ]'], self::texts($crews, '//nav[@class="panel-filter"]//a[@aria-current="page"]'));
    }

    public function test_islands_inside_main_carry_no_nonce_and_public_photos_off_offers_the_link_choice(): void
    {
        $form = view('paste.partials.photos-form', ['photos' => ['world' => 'e2e', 'max' => 8, 'start_url' => 'http://127.0.0.1/up/start', 'allowance' => null, 'public_off' => true], 'guest' => false])->render();
        $this->assertSame(1, self::nodes($form, '//fieldset[@data-photos and @data-public-off="1"]//div[@role="status"]/p[@data-photos-public-off and @hidden]/button[@data-photos-use-link]'));
        foreach (glob(resource_path('views/{account,community,crew,paste,user,pages}/*.blade.php'), GLOB_BRACE) ?: [] as $file) {
            $this->assertStringNotContainsString('cspNonce', (string) file_get_contents($file), $file);
        }
    }
}
