<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use App\Auth\Authenticator;
use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Data\Appeal;
use App\Core\Data\Bookmark;
use App\Http\Controllers\Account\CollectionController;
use App\Models\User;
use App\Support\Http\Notices;
use Carbon\CarbonImmutable;
use Illuminate\Foundation\Testing\RefreshDatabase;
use Illuminate\Support\Facades\Cache;
use Illuminate\Support\Facades\Http;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class CollectionsAndSocialTest extends TestCase
{
    use FakesCore;
    use ReadsViews;
    use RefreshDatabase;

    private const ID = 'Ab3dE5gH9jK1';

    private const COLLECTION = 'Co11ection01';

    /**
     * @param  array<string, mixed>  $collection
     * @param  array<string, bool>  $viewer
     * @return array<string, mixed>
     */
    private static function page(array $collection = [], array $viewer = [], int $page = 1, int $pages = 1): array
    {
        return [
            'collection' => self::collection($collection),
            'viewer' => $viewer + ['is_owner' => false, 'is_staff' => false, 'can_report' => true],
            'items' => [['position' => 1, 'paste_id' => self::ID, 'note' => 'see <this>', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste()]],
            'page' => $page,
            'pages' => $pages,
        ];
    }

    private function signedIn(): User
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $user = self::user();
        $this->actingAs($user);

        return $user;
    }

    public function test_public_collections_page_and_refuse_pages_past_the_end(): void
    {
        $this->core('GET /collections/'.self::COLLECTION, Http::response(self::page([], [], 1, 2)));
        $response = $this->get('/c/'.self::COLLECTION)->assertOk()->assertViewIs('collection.show');
        $this->assertSame('http://127.0.0.1/c/'.self::COLLECTION.'/feed.atom', $response->viewData('feedUrl'));
        $this->assertSame('http://127.0.0.1/c/'.self::COLLECTION.'/page/2', $response->viewData('next'));
        $this->assertFalse($response->viewData('noindex'));
        $this->assertSame('see &lt;this&gt;', e('see <this>'));
        $this->get('/c/'.self::COLLECTION.'/page/1')->assertNotFound();
        $this->get('/c/'.self::COLLECTION.'/page/11')->assertNotFound();
        $this->core('GET /collections/'.self::COLLECTION, Http::response(self::page([], [], 3, 2)));
        $this->get('/c/'.self::COLLECTION.'/page/3')->assertNotFound();
        Cache::flush();
        $this->core('GET /collections/'.self::COLLECTION, self::coreError(404, 'not_found'));
        $this->get('/c/'.self::COLLECTION)->assertNotFound();
        $this->core('GET /collections/'.self::COLLECTION, Http::response(self::page(['id' => 'Other0000000'])));
        $this->get('/c/'.self::COLLECTION)->assertStatus(503);
        $this->core('GET /collections/'.self::COLLECTION, Http::response(self::page(['visibility' => 'unlisted'])));
        $this->assertTrue($this->get('/c/'.self::COLLECTION)->viewData('noindex'));
    }

    public function test_collections_can_be_reported_but_not_by_their_owner(): void
    {
        $this->core('GET /collections/'.self::COLLECTION, Http::response(self::page([], ['is_owner' => true])));
        $this->get('/c/'.self::COLLECTION.'/report')->assertForbidden();
        $this->core('GET /collections/'.self::COLLECTION, Http::response(self::page()));
        $this->get('/c/'.self::COLLECTION.'/report')->assertOk()->assertViewHas('guest', true);

        $this->core('POST /reports', Http::response(['report' => ['id' => '0199a2b4-0000-7000-8000-000000000001', 'status' => 'open']], 201));
        $this->post('/c/'.self::COLLECTION.'/report', ['reason' => 'personal_data', 'details' => "gathers\r\npeople", 'pow_challenge' => '', 'pow_nonce' => ''])
            ->assertRedirect('/c/'.self::COLLECTION)->assertCookie(Notices::COOKIE, 'collection_report_filed');
        [$request] = $this->coreRequests('POST /reports');
        $this->assertSame(['paste_id' => null, 'collection_id' => self::COLLECTION, 'comment_id' => null, 'reason' => 'personal_data', 'details' => "gathers\npeople", 'pow' => null, 'review_token' => null], $this->coreBody($request));

        $this->post('/c/'.self::COLLECTION.'/report', ['reason' => 'nonsense'])->assertStatus(422)->assertViewIs('collection.report');
        $this->post('/c/'.self::COLLECTION.'/report', ['reason' => 'spam', 'details' => str_repeat('x', 1001)])->assertStatus(422)->assertViewHas('draftReason', 'spam');
        $this->assertCount(1, $this->coreRequests('POST /reports'));
        $this->core('POST /reports', self::coreError(409, 'duplicate_report'));
        $this->post('/c/'.self::COLLECTION.'/report', ['reason' => 'spam'])->assertRedirect('/c/'.self::COLLECTION)->assertCookie(Notices::COOKIE, 'report_duplicate');
    }

    public function test_user_collection_lists_show_only_public_active_ones(): void
    {
        $user = new User;
        $user->forceFill(['username' => 'alice_01', 'password' => 'tangerine-orbit-7731', 'role' => 'user', 'locale' => 'en'])->save();
        $user->refresh();
        $this->core('GET /users/'.$user->id.'/collections', Http::response(['items' => [
            self::collection(['owner_id' => $user->id]),
            self::collection(['id' => 'Unlisted0001', 'owner_id' => $user->id, 'visibility' => 'unlisted']),
        ], 'next' => null]));
        $response = $this->get('/u/alice_01/collections')->assertOk();
        $this->assertCount(1, $this->viewArray($response, 'collections'));
        $this->get('/u/nobody_here/collections')->assertNotFound();
        Cache::flush();
        $this->core('GET /users/'.$user->id.'/collections', Http::response(['items' => [self::collection()], 'next' => null]));
        $this->get('/u/alice_01/collections')->assertStatus(503);
    }

    public function test_collecting_a_paste(): void
    {
        $this->post('/p/'.self::ID.'/collect', ['collection_id' => self::COLLECTION])->assertRedirect('/login');
        $this->signedIn();
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $this->get('/p/'.self::ID.'/collect')->assertStatus(409);
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer(['can_collect' => true])]));
        $this->core('GET /account/collections', Http::response(['items' => [self::collection(['contains' => false])], 'next' => null]));
        $this->get('/p/'.self::ID.'/collect')->assertOk()->assertViewHas('collections')->assertViewHas('visibilities', ['public', 'unlisted', 'private'])->assertDontSee(':tag');
        [$list] = $this->coreRequests('GET /account/collections');
        $this->assertStringEndsWith('?limit=100&paste_id='.self::ID, $list->url());

        $item = ['item' => ['position' => 2, 'paste_id' => self::ID, 'note' => 'n', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste()]];
        $this->core('POST /collections/'.self::COLLECTION.'/items', Http::response($item, 201));
        $this->post('/p/'.self::ID.'/collect', ['collection_id' => self::COLLECTION, 'note' => 'n'])->assertRedirect('/p/'.self::ID)->assertSessionHas('notice.type', 'ok');
        [$add] = $this->coreRequests('POST /collections/'.self::COLLECTION.'/items');
        $this->assertSame(['paste_id' => self::ID, 'note' => 'n'], $this->coreBody($add));
        $this->post('/p/'.self::ID.'/collect', ['collection_id' => '../../mod/bulk'])->assertNotFound();
        $this->post('/p/'.self::ID.'/collect', ['collection_id' => self::COLLECTION, 'note' => "two\nlines"])->assertSessionHas('notice.type', 'error');
        $this->core('POST /collections/'.self::COLLECTION.'/items', self::coreError(409, 'duplicate'));
        $this->post('/p/'.self::ID.'/collect', ['collection_id' => self::COLLECTION])->assertSessionHas('notice.text', __('public.collect.duplicate'));
        $this->core('POST /collections/'.self::COLLECTION.'/items', self::coreError(403, 'banned'));
        $this->post('/p/'.self::ID.'/collect', ['collection_id' => self::COLLECTION])->assertSessionHas('notice.text', __('public.errors.banned'));

        $this->core('POST /collections', Http::response(['collection' => self::collection(['id' => 'New000000001', 'items' => 0])], 201));
        $this->core('POST /collections/New000000001/items', Http::response($item, 201));
        $token = $this->formToken('collection');
        $this->post('/p/'.self::ID.'/collect', ['title' => 'fresh', 'visibility' => 'private', 'form_token' => $token])->assertRedirect('/p/'.self::ID)->assertSessionHas('notice.type', 'ok');
        [$create] = $this->coreRequests('POST /collections');
        $this->assertSame(['title' => 'fresh', 'description' => '', 'visibility' => 'private'], $this->coreBody($create));
        $this->post('/p/'.self::ID.'/collect', ['title' => 'fresh', 'visibility' => 'private', 'form_token' => $token])->assertSessionHas('notice.type', 'info');
        $this->assertCount(1, $this->coreRequests('POST /collections'));
    }

    public function test_bookmarks_toggle_and_report_the_cap(): void
    {
        $this->signedIn();
        $this->core('POST /pastes/'.self::ID.'/bookmark', Http::response(null, 204));
        $this->post('/p/'.self::ID.'/bookmark')->assertRedirect('/p/'.self::ID)->assertSessionHas('notice.type', 'ok');
        $this->core('POST /pastes/'.self::ID.'/bookmark', self::coreError(409, 'limit_reached', ['fields' => ['bookmarks' => ['too_many']]]));
        $this->post('/p/'.self::ID.'/bookmark')->assertSessionHas('notice.type', 'error');
        $this->core('POST /pastes/'.self::ID.'/unbookmark', Http::response(null, 204));
        $this->post('/p/'.self::ID.'/unbookmark')->assertRedirect('/p/'.self::ID)->assertSessionHas('notice.text', __('public.bookmark.removed'));
        $this->post('/p/'.self::ID.'/unbookmark', ['return' => 'bookmarks'])->assertRedirect('/account/bookmarks');
        $this->post('/p/'.self::ID.'/unbookmark', ['return' => 'https://example.com/'])->assertRedirect('/p/'.self::ID);
        $this->assertNotSame('public.bookmark.removed', __('public.bookmark.removed'));
        $this->assertNotSame('public.bookmark.added', __('public.bookmark.added'));
        $this->core('POST /pastes/'.self::ID.'/bookmark', self::coreError(404, 'not_found'));
        $this->post('/p/'.self::ID.'/bookmark')->assertNotFound();
        $this->get('/p/'.self::ID.'/bookmark')->assertNotFound();

        $this->core('GET /account/bookmarks', Http::response(['items' => [
            ['paste_id' => self::ID, 'created_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste()],
            ['paste_id' => 'Gone00000001', 'created_at' => '2026-10-31T09:00:00Z', 'paste' => null],
        ], 'next' => null]));
        $bookmarks = $this->viewArray($this->get('/account/bookmarks')->assertOk(), 'bookmarks');
        $this->assertInstanceOf(Bookmark::class, $bookmarks[1]);
        $this->assertNull($bookmarks[1]->paste);
        $this->core('GET /account/bookmarks', Http::response(['items' => [['paste_id' => 'Gone00000001', 'created_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste()]], 'next' => null]));
        $this->get('/account/bookmarks')->assertStatus(503);
    }

    public function test_appeals_are_filed_once_per_decision(): void
    {
        $this->signedIn();
        $this->core('GET /pastes/'.self::ID.'/appeal', Http::response(['appeal' => null, 'appealable' => false, 'against' => null]));
        $this->get('/p/'.self::ID.'/appeal')->assertStatus(409);
        $this->core('GET /pastes/'.self::ID.'/appeal', Http::response(['appeal' => null, 'appealable' => true, 'against' => 'removed']));
        $this->core('GET /pastes/'.self::ID.'/meta', self::coreError(410, 'gone', ['reason' => 'removed']));
        $page = $this->get('/p/'.self::ID.'/appeal')->assertOk();
        $this->assertNull($page->viewData('paste'));
        $this->assertSame(self::ID, $page->viewData('pasteId'));

        $this->post('/p/'.self::ID.'/appeal', ['reason' => 'short', 'form_token' => $this->formToken('appeal')])->assertRedirect('/p/'.self::ID.'/appeal');
        $this->post('/p/'.self::ID.'/appeal', ['reason' => "bad \u{202E} char here", 'form_token' => $this->formToken('appeal')])->assertRedirect('/p/'.self::ID.'/appeal');
        $this->assertSame([], $this->coreRequests('POST /pastes/'.self::ID.'/appeal'));

        $this->core('POST /pastes/'.self::ID.'/appeal', Http::response(['appeal' => self::appeal(['against' => 'removed'])], 201));
        $token = $this->formToken('appeal');
        $this->post('/p/'.self::ID.'/appeal', ['reason' => "this was a mistake,\r\nplease look again", 'form_token' => $token])->assertRedirect('/account/appeals');
        [$request] = $this->coreRequests('POST /pastes/'.self::ID.'/appeal');
        $this->assertSame(['reason' => "this was a mistake,\nplease look again"], $this->coreBody($request));
        $this->post('/p/'.self::ID.'/appeal', ['reason' => 'this was a mistake again', 'form_token' => $token])->assertRedirect('/account/appeals')
            ->assertSessionHas('notice.text', $this->lang('validation.forms.appeal_already_filed'));
        $this->assertCount(1, $this->coreRequests('POST /pastes/'.self::ID.'/appeal'));

        $this->core('POST /pastes/'.self::ID.'/appeal', self::coreError(409, 'appeal_exists'));
        $this->post('/p/'.self::ID.'/appeal', ['reason' => 'this was a mistake again', 'form_token' => $this->formToken('appeal')])->assertRedirect('/account/appeals');

        $this->core('GET /account/appeals', Http::response(['items' => [self::appeal(['status' => 'denied', 'decided_at' => '2026-10-31T12:00:00Z', 'decision_note' => 'no', 'paste' => self::paste()])], 'next' => null]));
        $appeals = $this->viewArray($this->get('/account/appeals')->assertOk(), 'appeals');
        $this->assertInstanceOf(Appeal::class, $appeals[0]);
        $this->assertNull($appeals[0]->decidedByName);
        $this->core('GET /account/appeals', Http::response(['items' => [self::appeal(['owner_name' => 'mallory'])], 'next' => null]));
        $this->get('/account/appeals')->assertStatus(503);
    }

    public function test_the_owner_of_a_removed_paste_is_offered_an_appeal(): void
    {
        $this->signedIn();
        $this->core('GET /pastes/'.self::ID.'/view', self::coreError(410, 'gone', ['reason' => 'removed']));
        $this->core('GET /pastes/'.self::ID.'/appeal', Http::response(['appeal' => null, 'appealable' => true, 'against' => 'removed']));
        $this->get('/p/'.self::ID)->assertStatus(410)->assertViewHas('appealUrl', 'http://127.0.0.1/p/'.self::ID.'/appeal');
        $this->core('GET /pastes/'.self::ID.'/appeal', self::coreError(404, 'not_found'));
        $this->get('/p/'.self::ID)->assertStatus(410)->assertDontSee('/appeal', false);
    }

    public function test_managing_own_collections(): void
    {
        $user = $this->signedIn();
        $this->core('GET /account/collections', Http::response(['items' => [self::collection()], 'next' => null]));
        $this->get('/account/collections')->assertOk();
        $this->core('GET /account/collections', Http::response(['items' => [self::collection(['owner_id' => '0199a2b4-0000-7000-8000-00000000dead'])], 'next' => null]));
        $this->get('/account/collections')->assertStatus(503);

        $form = (string) $this->get('/account/collections/new')->assertOk()->getContent();
        $this->assertSame(1, preg_match_all('#<select id="visibility" name="visibility"[^>]*>(.*?)</select>#s', $form, $select));
        $this->assertSame(3, preg_match_all('#<option value="(public|unlisted|private)"#', $select[1][0] ?? '', $options));
        $this->assertSame(['public', 'unlisted', 'private'], $options[1]);
        $this->assertStringNotContainsString('public.visibility.', $form);
        $this->post('/account/collections/new', ['title' => '', 'visibility' => 'public', 'form_token' => $this->formToken('collection')])->assertRedirect('/account/collections/new');
        $this->post('/account/collections/new', ['title' => 'ok', 'visibility' => 'everyone', 'form_token' => $this->formToken('collection')])->assertRedirect('/account/collections/new');
        $this->post('/account/collections/new', ['title' => 'ok', 'visibility' => 'crew', 'form_token' => $this->formToken('collection')])->assertRedirect('/account/collections/new');
        $this->core('POST /collections', Http::response(['collection' => self::collection(['items' => 0])], 201));
        $this->post('/account/collections/new', ['title' => 'mine', 'description' => "a\r\nb", 'visibility' => 'unlisted', 'form_token' => $this->formToken('collection')])
            ->assertRedirect('/account/collections/'.self::COLLECTION);
        [$create] = $this->coreRequests('POST /collections');
        $this->assertSame(['title' => 'mine', 'description' => "a\nb", 'visibility' => 'unlisted'], $this->coreBody($create));

        $this->core('GET /collections/'.self::COLLECTION, Http::response(self::page([], ['is_owner' => false])));
        $this->get('/account/collections/'.self::COLLECTION)->assertNotFound();
        $this->core('GET /collections/'.self::COLLECTION, Http::response(self::page([], ['is_owner' => true])));
        $this->get('/account/collections/'.self::COLLECTION)->assertOk();

        $item = ['item' => ['position' => 2, 'paste_id' => 'Zz9Yy8Xx7Ww6', 'note' => '', 'added_at' => '2026-10-31T09:00:00Z', 'paste' => self::paste(['id' => 'Zz9Yy8Xx7Ww6'])]];
        $this->core('POST /collections/'.self::COLLECTION.'/items', Http::response($item, 201));
        $this->post('/account/collections/'.self::COLLECTION.'/items', ['paste' => 'http://127.0.0.1/p/Zz9Yy8Xx7Ww6#k2=secret'])->assertRedirect('/account/collections/'.self::COLLECTION);
        [$add] = $this->coreRequests('POST /collections/'.self::COLLECTION.'/items');
        $this->assertSame(['paste_id' => 'Zz9Yy8Xx7Ww6', 'note' => ''], $this->coreBody($add));
        foreach (['https://evil.example/p/Zz9Yy8Xx7Ww6', 'http://127.0.0.1/p/Zz9Yy8Xx7Ww6/raw', 'Zz9Yy8Xx7Ww', ''] as $bad) {
            $this->post('/account/collections/'.self::COLLECTION.'/items', ['paste' => $bad]);
        }
        $this->assertCount(1, $this->coreRequests('POST /collections/'.self::COLLECTION.'/items'));
        $this->assertSame('Zz9Yy8Xx7Ww6', CollectionController::pasteReference(' Zz9Yy8Xx7Ww6 '));

        $this->core('POST /collections/'.self::COLLECTION.'/items/'.self::ID.'/move', Http::response(null, 204));
        $this->post('/account/collections/'.self::COLLECTION.'/items/'.self::ID.'/move', ['direction' => 'up', 'current' => '3'])->assertRedirect('/account/collections/'.self::COLLECTION);
        $this->post('/account/collections/'.self::COLLECTION.'/items/'.self::ID.'/move', ['position' => '7']);
        $this->post('/account/collections/'.self::COLLECTION.'/items/'.self::ID.'/move', ['position' => '501']);
        $this->post('/account/collections/'.self::COLLECTION.'/items/'.self::ID.'/move', ['direction' => 'up', 'current' => '1']);
        $moves = $this->coreRequests('POST /collections/'.self::COLLECTION.'/items/'.self::ID.'/move');
        $this->assertSame([['position' => 2], ['position' => 7]], array_map($this->coreBody(...), $moves));

        $this->core('POST /collections/'.self::COLLECTION.'/delete', Http::response(null, 204));
        $this->post('/account/collections/'.self::COLLECTION.'/delete', ['confirm' => '1'])->assertRedirect('/account/reauth');
        $this->withSession([Authenticator::REAUTH_AT => CarbonImmutable::now()->getTimestamp()]);
        $this->post('/account/collections/'.self::COLLECTION.'/delete')->assertRedirect('/account/collections/'.self::COLLECTION);
        $this->assertSame([], $this->coreRequests('POST /collections/'.self::COLLECTION.'/delete'));
        $this->post('/account/collections/'.self::COLLECTION.'/delete', ['confirm' => '1'])->assertRedirect('/account/collections');
        $deletes = $this->coreRequests('POST /collections/Co11ection01/delete');
        $this->assertCount(1, $deletes);
        $this->assertStringContainsString($user->id, self::header($deletes[0], 'X-Doxland-Actor'));
    }

    public function test_trending_stats_and_verify_pages(): void
    {
        $this->core('GET /trending', Http::response(['computed_at' => '2026-10-31T09:00:00Z', 'items' => [['rank' => 1, 'score' => 3.25, 'uniques' => 12, 'paste' => self::paste()]]]));
        $trending = $this->get('/trending')->assertOk();
        $this->assertCount(1, $this->viewArray($trending, 'items'));
        [$request] = $this->coreRequests('GET /trending');
        $this->assertStringEndsWith('?limit=50', $request->url());

        $days = [];
        for ($i = 0; $i < 30; $i++) {
            $days[] = ['day' => gmdate('Y-m-d', 1_790_000_000 + $i * 86400), 'pastes' => $i];
        }
        $this->core('GET /stats/public', Http::response(['days' => $days, 'syntaxes' => [], 'totals' => [
            'active_pastes' => 1, 'public_pastes' => 1, 'pastes_last_24h' => 1, 'pastes_30d' => 1, 'collections' => 0,
        ], 'kinds' => array_map(static fn (string $kind): array => ['kind' => $kind, 'pastes' => 0], ['text', 'code', 'mixed', 'data', 'log', 'diff', 'markdown', 'art']),
            'kinds_pending' => 0, 'computed_at' => '2026-10-31T09:00:00Z']));
        $this->assertSame(0, $this->get('/stats')->assertOk()->viewData('accounts'));

        $this->get('/verify')->assertOk()->assertViewHas('manifest', null);
    }
}
