<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\Page;
use App\Core\Data\PasteMeta;
use App\Core\Data\Viewer;
use App\View\Keyboard;
use Illuminate\Support\Facades\Blade;
use Illuminate\Support\Facades\Http;
use Illuminate\Support\ViewErrorBag;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class PublicPagesTest extends TestCase
{
    use RendersPages;

    public function test_language_page_lists_every_locale_with_its_code_and_direction(): void
    {
        $html = (string) $this->withUnencryptedCookie('doxland_locale', 'tr')->get('/language')->assertOk()->getContent();
        $this->assertSame(26, mb_substr_count($html, '<li><form method="post" action="http://127.0.0.1/language" data-nav="reload">'));
        $this->assertSame(1, mb_substr_count($html, '<li class="current"><form method="post" action="http://127.0.0.1/language" data-nav="reload">'));
        $this->assertSame(27, mb_substr_count($html, '<span class="lang-code" dir="ltr" aria-hidden="true">'));
        $this->assertStringContainsString('lang="ar" dir="rtl" >[&nbsp;العربية&nbsp;]</button>', $html);
        $this->assertStringContainsString('lang="tr" dir="ltr"  aria-current="true" >[&nbsp;türkçe&nbsp;]</button>', $html);
        $this->assertSame(1, mb_substr_count($html, 'aria-current="true"'));
    }

    public function test_the_search_box_puts_the_button_next_to_the_words_and_the_type_under_them(): void
    {
        $html = (string) $this->get('/search')->assertOk()->getContent();
        $this->assertSame(1, self::nodes($html, '//form[@role="search"]//span[@class="inline-ctl"]/input[@type="search" and @id="q" and @name="q" and @placeholder="words to find"]/following-sibling::button[contains(@class, "primary")]'));
        $this->assertSame(['show:'], self::texts($html, '//form[@role="search"]//label[@for="kind"]'));
        $this->assertSame(9, self::nodes($html, '//select[@id="kind"]/option'));
        $this->assertSame(['encrypted pastes are never searchable.'], self::texts($html, '//main/p[@class="hint"]'));
    }

    public function test_new_paste_form_keeps_the_text_left_to_right_on_rtl_pages(): void
    {
        $html = (string) $this->withUnencryptedCookie('doxland_locale', 'ar')->get('/new')->assertOk()->getContent();
        $this->assertStringContainsString('<html lang="ar" dir="rtl"', $html);
        $this->assertSame(1, self::nodes($html, '//textarea[@id="content" and @name="content" and contains(@class, "paste-input") and @dir="ltr"]'));
        $this->assertSame(1, self::nodes($html, '//form[@id="paste-form" and @data-e2e and @data-content-max]'));
    }

    public function test_form_token_field_renders_only_well_formed_tokens(): void
    {
        $token = str_repeat('Ab_-', 10).'xyz';
        $this->assertSame('<input type="hidden" name="form_token" value="'.$token.'">', trim(Blade::render('<x-form-token :token="$t" />', ['t' => $token])));
        foreach ([null, '', 'short', $token.'x', str_repeat('a', 42).'"', str_repeat('a', 42).'/', ['x'], 43] as $bad) {
            $this->assertSame('', trim(Blade::render('<x-form-token :token="$t" />', ['t' => $bad])));
        }
    }

    public function test_new_paste_form_carries_a_fresh_token_and_explains_an_expired_one(): void
    {
        $html = (string) $this->get('/new')->assertOk()->getContent();
        $this->assertMatchesRegularExpression('#<input type="hidden" name="form_token" value="[A-Za-z0-9_-]{43,160}">#', $html);
        $html = (string) $this->post('/new', ['content' => 'kept text', 'title' => '', 'syntax' => 'text', 'expiry' => 'never', 'visibility' => 'public', 'comments_enabled' => '1'])->assertStatus(422)->getContent();
        $this->assertStringContainsString('kept text</textarea>', $html);
        $this->assertMatchesRegularExpression('#name="form_token" value="[A-Za-z0-9_-]{43,160}"#', $html);
        $this->assertStringNotContainsString('id="form-errors"', $html);
    }

    public function test_the_comment_form_carries_its_own_token_and_counter_and_suggests_names_from_the_page(): void
    {
        $token = str_repeat('c', 43);
        $html = view('paste.partials.comments', [
            'paste' => PasteMeta::fromArray(self::paste()),
            'viewer' => Viewer::fromArray(self::viewer(['can_comment' => true])),
            'comments' => new Page([], null),
            'withForm' => true,
            'commentFormToken' => $token,
            'mentionNames' => ['alice_01', '</script><b>'],
            'errors' => new ViewErrorBag,
        ])->render();
        $this->assertMatchesRegularExpression('#<form method="post" action="http://127\.0\.0\.1/p/Ab3dE5gH9jK1/comments" class="form comment-form"\s*>\s*<input type="hidden" name="_token" value="[^"]*"(?: autocomplete="off")?>\s*<input type="hidden" name="form_token" value="'.$token.'">#', $html);
        $this->assertSame(1, self::nodes($html, '//textarea[@id="comment-body" and @name="body" and @maxlength="2000" and @data-remaining and @data-mentions and @placeholder="type @ and a name to mention someone."]'));
        $this->assertSame(['comments (0)'], self::texts($html, '//h2[@id="comments-title"]'));
        $this->assertSame(['no comments yet.'], self::texts($html, '//p[@class="empty"]'));
        $this->assertStringContainsString('<script type="application/json" id="doxland-mention-names">["alice_01","\u003C/script\u003E\u003Cb\u003E"]</script>', $html);
    }

    public function test_report_forms_list_reasons_as_radio_rows_with_one_send_button(): void
    {
        $this->core('GET /pastes/'.self::ID.'/meta', Http::response(['paste' => self::paste(), 'viewer' => self::viewer()]));
        $html = (string) $this->get('/p/'.self::ID.'/report')->assertOk()->getContent();
        $this->assertSame(8, self::nodes($html, '//fieldset[@class="radios"]/label[@class="check"]/input[@type="radio" and @name="reason" and @required]'));
        $this->assertSame(1, self::nodes($html, '//textarea[@id="details" and @name="details" and @maxlength="1000" and @data-remaining and @aria-describedby="details-hint "]'));
        $this->assertSame(['[ send report ]'], self::texts($html, '//button[contains(@class, "primary")]'));
        $this->assertStringNotContainsString('<select id="reason"', $html);
    }

    public function test_docs_keep_samples_left_to_right_and_label_every_table_cell_for_phones(): void
    {
        foreach (['/docs/api' => 3, '/docs/cli' => 5] as $path => $tables) {
            $html = (string) $this->withUnencryptedCookie('doxland_locale', 'fa')->get($path)->assertOk()->getContent();
            $this->assertGreaterThan(0, self::nodes($html, '//pre[@class="sample" and @dir="ltr" and @data-scroll-box and @tabindex="0" and @role="region" and @aria-label and @data-cue]'));
            $this->assertSame(0, mb_substr_count($html, '<pre class="sample">'));
            $this->assertSame($tables, self::nodes($html, '//table[@class="cards"]'), $path);
            $this->assertSame(0, self::nodes($html, '//table[@class="cards"]/tbody/tr/td[not(@data-label)]'), $path);
            $this->assertSame(0, self::nodes($html, '//main//code[not(@dir="ltr")]'), $path);
        }
    }

    public function test_the_keyboard_page_renders_every_shortcut_of_the_data_file_with_words_in_both_source_languages(): void
    {
        $rows = Keyboard::rows();
        $html = $this->page('/keyboard', 'keyboard', []);
        $this->assertSame(count($rows), self::nodes($html, '(//table[contains(@class, "keys-table")])[1]/tbody/tr'));
        $this->assertSame(1, self::nodes($html, '//form[@data-keys-form and @action="http://127.0.0.1/prefs/keys"]/button[@name="keys" and @value="0" and @aria-pressed="true"]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-terminal-open and @hidden]'));
        foreach ($rows as $row) {
            foreach (['en', 'tr'] as $locale) {
                $this->assertTrue(trans()->hasForLocale('public.keyboard.'.$row['action'], $locale), $locale.' '.$row['action']);
                $this->assertTrue(trans()->hasForLocale('public.keyboard.scopes.'.$row['scope'], $locale), $locale.' '.$row['scope']);
            }
        }
        $this->assertStringContainsString('<kbd dir="ltr">g</kbd> <kbd dir="ltr">h</kbd>', $html);
        $this->assertStringContainsString('<kbd dir="ltr">Ctrl</kbd>+<kbd dir="ltr">Enter</kbd> or <kbd dir="ltr">Meta</kbd>+<kbd dir="ltr">Enter</kbd>', $html);
    }

    public function test_the_banner_tool_works_as_a_page_and_explains_itself_without_javascript(): void
    {
        $html = $this->page('/tools/banner', 'tools.banner', []);
        $tool = '//div[@data-banner-tool]';
        $this->assertSame(1, self::nodes($html, $tool.'//input[@data-banner-words and @maxlength="24" and @dir="ltr"]'));
        $this->assertSame(4, self::nodes($html, $tool.'//input[@type="radio" and @name="banner_font"]'));
        $this->assertSame(1, self::nodes($html, $tool.'//pre[@data-banner-preview and @dir="ltr" and @tabindex="0"]'));
        $this->assertSame(1, self::nodes($html, $tool.'//button[@data-banner-copy and @hidden]'));
        $this->assertSame(1, self::nodes($html, $tool.'//button[@data-banner-use and @hidden and contains(@class, "primary")]'));
        $this->assertSame(1, self::nodes($html, $tool.'//noscript'));
    }

    public function test_terms_and_privacy_start_with_a_short_summary_in_plain_words(): void
    {
        foreach (['/tos', '/privacy'] as $path) {
            $html = (string) $this->get($path)->assertOk()->getContent();
            $this->assertSame(['in short'], self::texts($html, '//section[@class="in-short"]/h3'), $path);
            $this->assertGreaterThanOrEqual(3, self::nodes($html, '//section[@class="in-short"]/ul/li'), $path);
        }
        $privacy = (string) $this->get('/privacy')->getContent();
        $this->assertStringContainsString('reactions are counts. nobody, not even the staff, sees who reacted.', $privacy);
        $this->assertStringContainsString('how your pastes are protected', $privacy);
    }
}
