<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\PasteMeta;
use App\Core\Data\ViewContent;
use App\Core\Data\Viewer;
use App\Support\CodePrefs;
use App\Support\Integrity\Subresources;
use App\View\JsonScript;
use Illuminate\Support\Facades\File;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\ViewErrorBag;
use Tests\Feature\Public\Concerns\FakesCore;
use Tests\TestCase;

final class SubresourceIntegrityTest extends TestCase
{
    use FakesCore;

    protected function setUp(): void
    {
        parent::setUp();
        $this->withVite();
        $this->app->usePublicPath(__DIR__.'/Fixtures/public');
        $this->app->instance(Subresources::class, new Subresources(public_path('build/integrity.json'), false));
        Http::fake(['*' => Http::response(['active_pastes' => 1, 'pastes_last_24h' => 1])]);
    }

    /**
     * @param  view-string  $view
     * @param  array<string, mixed>  $data
     */
    private function render(string $view, array $data): string
    {
        return view($view, $data + ['errors' => new ViewErrorBag])->render();
    }

    private function assertEveryResourceIsPinned(string $html): void
    {
        preg_match_all('#<(script|link)\b[^>]*>#', $html, $tags);
        $pinned = 0;
        foreach ($tags[0] as $tag) {
            if (str_starts_with($tag, '<script') && preg_match('#\bsrc="#', $tag) !== 1) {
                $this->assertMatchesRegularExpression('#type="application/json"#', $tag);

                continue;
            }
            if (str_starts_with($tag, '<link') && preg_match('#rel="(stylesheet|modulepreload|preload)"#', $tag) !== 1) {
                continue;
            }
            $this->assertMatchesRegularExpression('#\bintegrity="sha384-[A-Za-z0-9+/]{64}"#', $tag, $tag);
            $this->assertMatchesRegularExpression('#(src|href)="http://127\.0\.0\.1/build/assets/#', $tag, $tag);
            $pinned++;
        }
        $this->assertGreaterThan(0, $pinned);
    }

    public function test_every_template_loads_scripts_and_styles_only_through_vite(): void
    {
        foreach (File::allFiles(resource_path('views')) as $file) {
            $source = $file->getContents();
            $this->assertDoesNotMatchRegularExpression('#<script\b(?![^>]*type="application/json")#', $source, $file->getRelativePathname());
            $this->assertDoesNotMatchRegularExpression('#<link\b[^>]*rel="(stylesheet|modulepreload|preload)"#', $source, $file->getRelativePathname());
            $this->assertDoesNotMatchRegularExpression('#\bon[a-z]+="#', $source, $file->getRelativePathname());
            $this->assertStringNotContainsString('javascript:', $source, $file->getRelativePathname());
        }
    }

    public function test_site_pages_pin_every_entry_and_chunk(): void
    {
        $content = ViewContent::fromArray(self::documentContent(self::textDocument("x\n")), 10_000, 1_048_576);
        $paste = [
            'paste' => PasteMeta::fromArray(self::paste(['syntax' => 'text', 'display' => 'auto', 'kind' => 'text', 'lang' => 'en', 'dir' => 'ltr'])),
            'viewer' => Viewer::fromArray(self::viewer()),
            'document' => $content->document,
            'view' => 'auto',
            'display' => 'auto',
            'viewSwitch' => [['view' => 'auto', 'url' => 'http://127.0.0.1/p/Ab3dE5gH9jK1', 'current' => true]],
            'codePrefs' => CodePrefs::defaults(),
            'fallback' => null,
            'canonical' => null,
            'copyText' => 'x',
            'envelope' => null,
            'comments' => null,
            'commentsNext' => null,
            'burned' => false,
            'grantSeconds' => null,
            'viewsLeft' => null,
            'commentFormToken' => null,
            'noindex' => false,
            'appeal' => null,
            'appealable' => false,
            'reactions' => null,
            'canReact' => false,
            'hasNext' => false,
            'similar' => [],
            'mentionNames' => [],
            'discoverable' => false,
        ];
        $show = $this->render('paste.show', $paste);
        $this->assertEveryResourceIsPinned($show);
        $font = '<link rel="preload" href="http://127.0.0.1/build/assets/doxland-mono-latin-400-fixture.woff2" as="font" type="font/woff2" integrity="sha384-LHJByLj58NZ7GgqnNA//vPw71ELvONHHpcLElZXiiUGKxnt6/nQJu1gD7sHW7B8B" crossorigin="anonymous">';
        $this->assertSame(1, mb_substr_count($show, $font));
        $this->assertSame(1, mb_substr_count($show, 'as="font"'));
        $this->assertLessThan((int) mb_strpos($show, 'doxland-fixture.css'), (int) mb_strpos($show, $font));
        $this->assertStringContainsString('/build/assets/paste-view-fixture.js', $show);
        $this->assertStringContainsString('/build/assets/i18n-fixture.js', $show);
        $this->assertEveryResourceIsPinned($this->render('pages.verify', ['manifest' => null, 'assets' => [], 'digestValid' => false]));
        $this->assertEveryResourceIsPinned($this->render('paste.edit', [
            'paste' => PasteMeta::fromArray(self::paste()),
            'values' => ['title' => '', 'content' => 'x', 'syntax' => 'text', 'visibility' => 'public', 'expiry' => 'keep', 'message' => ''],
            'fieldErrors' => [],
            'retryAfter' => null,
            'syntaxes' => ['text' => 'Plain text'],
            'expiries' => ['never'],
            'displays' => ['auto', 'text', 'code'],
            'visibilities' => ['public'],
            'formToken' => null,
            'baseRevision' => 1,
            'conflictDiff' => null,
            'envelope' => JsonScript::encode('x'),
            'contentMax' => 1_048_576,
            'fieldsMeta' => [],
        ]));
    }

    public function test_the_embed_pins_its_only_stylesheet_and_loads_no_script(): void
    {
        $content = ViewContent::fromArray(self::highlighted([[['tx', 'x']]]), 1_000, 262_144);
        $html = $this->render('paste.embed', [
            'paste' => PasteMeta::fromArray(self::paste()),
            'document' => $content->document,
            'view' => 'code',
            'display' => 'code',
            'viewSwitch' => [],
            'codePrefs' => CodePrefs::defaults(),
            'fallback' => null,
            'url' => 'http://127.0.0.1/p/Ab3dE5gH9jK1',
        ]);
        $this->assertEveryResourceIsPinned($html);
        $this->assertStringContainsString('/build/assets/embed-fixture.css', $html);
        $this->assertStringNotContainsString('as="font"', $html);
        $this->assertStringNotContainsString('<script', $html);
        $this->assertStringNotContainsString('doxland-fixture.css', $html);
    }
}
