<?php

declare(strict_types=1);

namespace Tests\Feature\Public;

use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Http\Response as IlluminateResponse;
use Illuminate\Support\Facades\Http;
use Illuminate\Testing\TestResponse;
use Symfony\Component\HttpFoundation\Request as SymfonyRequest;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class CleanUrlsTest extends TestCase
{
    use FakesCore;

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

    public function test_query_strings_on_pages_redirect_to_the_clean_path(): void
    {
        foreach ([
            '/archive?page=2' => '/archive', '/?utm=x' => '/', '/p/Ab3dE5gH9jK1?raw=1' => '/p/Ab3dE5gH9jK1', '/search/foo?' => '/search/foo',
            '/search/%C5%9F%20x?a' => '/search/%C5%9F%20x', '/p/Ab3dE5gH9jK1?view=code' => '/p/Ab3dE5gH9jK1', '/p/Ab3dE5gH9jK1/as/code?wrap=1' => '/p/Ab3dE5gH9jK1/as/code',
            '/archive?kind=text' => '/archive', '/archive/kind/text?x' => '/archive/kind/text', '/search/foo/kind/log?kind=text' => '/search/foo/kind/log',
            '/p/Ab3dE5gH9jK1/as/text/' => '/p/Ab3dE5gH9jK1/as/text', '/archive/kind/text/' => '/archive/kind/text',
        ] as $from => $to) {
            $response = $this->raw('GET', $from);
            $response->assertStatus(301);
            $this->assertSame($to, $response->headers->get('Location'));
        }
        Http::assertNothingSent();
    }

    public function test_trailing_slashes_are_removed(): void
    {
        $response = $this->raw('GET', '/archive/');
        $response->assertStatus(301);
        $this->assertSame('/archive', $response->headers->get('Location'));
        $this->assertSame('/docs/api', $this->raw('GET', '/docs/api///')->headers->get('Location'));
        $this->assertSame('/archive', $this->raw('HEAD', '/archive/?x=1')->headers->get('Location'));
    }

    public function test_protocol_relative_and_backslash_paths_never_redirect_off_site(): void
    {
        foreach (['//evil.example/', '//evil.example', '///evil.example/', '/\\evil.example/', '/%5Cevil.example/', '//evil.example/?x'] as $uri) {
            $response = $this->raw('GET', $uri);
            $response->assertNotFound();
            $this->assertNull($response->headers->get('Location'));
        }
    }

    public function test_posts_with_a_query_string_are_refused(): void
    {
        $this->raw('POST', '/search?q=x')->assertStatus(400);
        $this->raw('POST', '/language?locale=tr')->assertStatus(400);
        $this->raw('POST', '/new?x=1')->assertStatus(400);
        $this->raw('POST', '/prefs/code?wrap=1')->assertStatus(400);
        $this->assertSame([], $this->coreRequests('POST /pastes'));
        $this->assertSame([], $this->coreRequests('GET /search'));
    }

    public function test_route_constraints_reject_malformed_parameters(): void
    {
        foreach ([
            '/p/short', '/p/Ab3dE5gH9jK1x', '/p/Ab3dE5gH9jK!', '/u/Alice', '/u/ab', '/archive/after/short', '/archive/after/'.str_repeat('a', 201),
            '/p/Ab3dE5gH9jK1/report/c/NOT-A-UUID', '/p/short/as/text', '/p/Ab3dE5gH9jK1/as/text/extra', '/p/Ab3dE5gH9jK1/rev/0/as/code',
            '/p/Ab3dE5gH9jK1/rev/101/as/code', '/archive/kind/text/after/short', '/search/foo/kind/text/after/short',
        ] as $path) {
            $this->get($path)->assertNotFound();
        }
        $this->assertSame([], $this->coreRequests('GET /archive'));
    }

    public function test_generated_links_never_contain_query_strings(): void
    {
        $this->core('GET /archive', Http::response(['items' => [self::paste()], 'next' => 'AbCdEfGhIjKlMnOpQr']));
        $html = (string) $this->get('/archive')->getContent();
        preg_match_all('/href="([^"]*)"/', $html, $links);
        $this->assertNotEmpty($links[1]);
        foreach ($links[1] as $link) {
            $this->assertStringNotContainsString('?', $link);
        }
        $this->assertStringContainsString('/archive/after/AbCdEfGhIjKlMnOpQr', $html);
    }
}
