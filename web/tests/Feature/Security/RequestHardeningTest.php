<?php

declare(strict_types=1);

namespace Tests\Feature\Security;

use App\Auth\Middleware\EnsureSessionIsValid;
use App\Core\Data\PasteMeta;
use App\Http\Controllers\Public\PasteActionController;
use App\Http\Controllers\Public\SearchController;
use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Http\Response as IlluminateResponse;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Request as SymfonyRequest;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\Support\ReadsViews;
use Tests\TestCase;

final class RequestHardeningTest extends TestCase
{
    use FakesCore;
    use ReadsViews;

    private const ID = 'Ab3dE5gH9jK1';

    private const TOKEN = 'dlt_AbCdEfGhIjKlMnOpQrStUvWxYz0123456789-_abcde';

    public function test_a_method_override_field_cannot_turn_a_post_into_a_get(): void
    {
        $this->core('POST /pastes/'.self::ID.'/delete', Http::response(null, 204));
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(['owner_id' => null, 'owner_name' => null]), 'viewer' => self::viewer(['can_delete' => true])]));
        $this->post('/p/'.self::ID.'/delete', ['_method' => 'GET', 'delete_token' => self::TOKEN])->assertStatus(303)->assertRedirect('/');
        $this->assertCount(1, $this->coreRequests('POST /pastes/'.self::ID.'/delete'));
        $this->assertSame([], $this->coreRequests('GET /pastes/'.self::ID.'/meta'));
    }

    public function test_the_framework_file_serving_routes_are_not_registered(): void
    {
        $this->assertFalse(app('router')->has('storage.local'));
        $this->assertFalse(app('router')->has('storage.local.upload'));
        $this->get('/storage/private.txt')->assertNotFound();
    }

    public function test_a_method_override_header_is_ignored(): void
    {
        $this->post('/search', ['q' => 'needle'], ['X-HTTP-Method-Override' => 'GET'])->assertStatus(303)->assertRedirect('http://127.0.0.1/search/needle');
        $this->assertSame('POST', Request::create('/x', 'POST', ['_method' => 'PUT'])->getMethod());
    }

    public function test_forking_never_widens_who_can_read_the_text(): void
    {
        $this->assertSame('private', PasteActionController::forkVisibility(self::meta(['visibility' => 'private']), true));
        $this->assertSame('unlisted', PasteActionController::forkVisibility(self::meta(['visibility' => 'private']), false));
        $this->assertSame('unlisted', PasteActionController::forkVisibility(self::meta(['visibility' => 'unlisted']), true));
        $this->assertSame('unlisted', PasteActionController::forkVisibility(self::meta(['visibility' => 'public', 'has_password' => true]), true));
        $this->assertSame('public', PasteActionController::forkVisibility(self::meta(['visibility' => 'public']), false));
    }

    /** @param array<string, mixed> $overrides */
    private static function meta(array $overrides): PasteMeta
    {
        return PasteMeta::fromArray(self::paste($overrides));
    }

    public function test_forking_a_private_paste_preselects_private(): void
    {
        $this->withoutMiddleware(EnsureSessionIsValid::class);
        $this->core('GET /pastes/'.self::ID.'/content', Http::response(['paste' => self::paste(['visibility' => 'private']), 'content' => "secret\n"]));
        $user = self::user();
        $this->actingAs($user)->post('/p/'.self::ID.'/fork')->assertStatus(303)->assertRedirect('/new')
            ->assertSessionHas('fork_draft.visibility', 'private');
        $this->assertSame('private', $this->viewArray($this->actingAs($user)->get('/new')->assertOk(), 'values')['visibility']);
    }

    public function test_a_visibility_the_form_cannot_offer_never_falls_back_to_public(): void
    {
        $response = $this->withGuestSession(['fork_draft' => [
            'fork_of' => self::ID, 'fork_rev' => 1, 'title' => 't', 'syntax' => 'text', 'content' => 'c',
            'visibility' => 'private', 'envelope' => null, 'encrypted' => false,
        ]])->get('/new')->assertOk();
        $this->assertSame('unlisted', $this->viewArray($response, 'values')['visibility']);
        $this->assertSame(['public', 'unlisted'], $response->viewData('visibilities'));

        $refused = $this->post('/new', [
            'form_token' => $this->formToken(), 'title' => 't', 'content' => "c\n", 'syntax' => 'text', 'expiry' => 'never',
            'visibility' => 'private', 'comments_enabled' => '1', 'encrypted' => '0',
        ])->assertStatus(422);
        $this->assertSame('unlisted', $this->viewArray($refused, 'values')['visibility']);
        $this->assertSame(['private_requires_account'], $this->fieldError($refused, 'visibility'));
        $this->assertSame([], $this->coreRequests('POST /pastes'));
    }

    public function test_control_characters_in_the_path_are_never_redirected(): void
    {
        foreach (["/\t/evil.example/", "/\t/evil.example?x", "/\n/evil.example/", '/%09/evil.example/', '/archive%0A/', "/archive\x7F/", '/a b/'] as $uri) {
            $response = $this->raw('GET', $uri);
            $response->assertNotFound();
            $this->assertNull($response->headers->get('Location'), $uri);
        }
    }

    public function test_encoded_spaces_in_search_paths_still_work(): void
    {
        $this->core('GET /search', Http::response(['query' => 'foo bar', 'mode' => 'fts', 'items' => [], 'next' => null]));
        $this->raw('GET', '/search/foo%20bar')->assertOk();
    }

    public function test_search_queries_drop_bidirectional_controls(): void
    {
        $this->assertSame('abcdef', SearchController::normalise("abc\u{202E}def"));
        $this->assertSame('ab cd', SearchController::normalise("ab\u{2066} \u{2069}cd\u{200F}"));
        $this->assertNull(SearchController::normalise("\u{202E}a\u{202C}"));
        $this->post('/search', ['q' => "evil\u{202E}txt.exe"])->assertStatus(303)->assertRedirect('http://127.0.0.1/search/eviltxt.exe');
        $this->get('/search/'.rawurlencode("evil\u{202E}txt.exe"))->assertStatus(301)->assertRedirect('http://127.0.0.1/search/eviltxt.exe');
        $this->assertSame([], $this->coreRequests('GET /search'));
    }

    public function test_page_titles_are_escaped_exactly_once(): void
    {
        $this->core('GET /pastes/'.self::ID.'/view', Http::response([
            'paste' => self::paste(['title' => 'a & b <x>']),
            'viewer' => self::viewer(),
            'content' => self::highlighted([[['tx', 'x']]]),
        ]));
        $this->core('GET /pastes/'.self::ID.'/comments', Http::response(['items' => [], 'next' => null]));
        $html = (string) $this->get('/p/'.self::ID)->assertOk()->getContent();
        $this->assertStringContainsString('<title>a &amp; b &lt;x&gt; - doxland', $html);
        $this->assertStringNotContainsString('&amp;amp;', $html);
        $this->assertStringNotContainsString('<x>', $html);
    }

    /** @return TestResponse<IlluminateResponse> */
    private function raw(string $method, string $uri): TestResponse
    {
        $request = Request::createFromBase(new SymfonyRequest([], [], [], [], [], [
            'REQUEST_METHOD' => $method,
            'REQUEST_URI' => $uri,
            'HTTP_HOST' => '127.0.0.1',
            'SERVER_NAME' => '127.0.0.1',
            'SERVER_PORT' => '80',
            'REMOTE_ADDR' => '127.0.0.1',
        ]));

        return TestResponse::fromBaseResponse($this->app->make(Kernel::class)->handle($request));
    }

    public function test_unknown_paths_answer_404_for_every_method_and_never_reveal_allowed_methods(): void
    {
        foreach (['POST', 'PUT', 'PATCH', 'DELETE', 'OPTIONS'] as $method) {
            foreach (['/nowhere', '/admin/nothing/here', '/p/Ab3dE5gH9jK1', '/archive'] as $path) {
                $response = $this->call($method, $path);
                $this->assertSame(404, $response->getStatusCode(), $method.' '.$path);
                $this->assertFalse($response->headers->has('Allow'), $method.' '.$path);
            }
        }
    }
}
