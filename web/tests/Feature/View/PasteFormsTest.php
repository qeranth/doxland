<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\Core\Data\DiscoverHome;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class PasteFormsTest extends TestCase
{
    use RendersPages;

    /**
     * @param  array<string, mixed>  $values
     * @param  array<string, mixed>  $extra
     * @return array<string, mixed>
     */
    private static function form(array $values = [], array $extra = []): array
    {
        return array_merge([
            'values' => array_merge(['title' => '', 'content' => '', 'syntax' => 'auto', 'display' => 'auto', 'expiry' => '1M', 'visibility' => 'public', 'comments_enabled' => true, 'burn_after_read' => false, 'max_views' => ''], $values),
            'fieldErrors' => [], 'retryAfter' => null, 'displays' => ['auto', 'text', 'code'],
            'syntaxes' => ['auto' => 'find out automatically', 'python' => 'Python'], 'fork' => null, 'forkEnvelope' => null,
            'expiries' => ['10m', '1h', '1d', '1w', '1M'], 'visibilities' => ['public', 'unlisted'], 'challenge' => null, 'powRequired' => false,
            'contentMax' => 1_572_864, 'fieldsMeta' => [], 'guest' => true, 'formToken' => str_repeat('f', 43), 'who' => 'public', 'canPrivate' => false,
            'contest' => null, 'termTitle' => null,
        ], $extra);
    }

    public function test_the_new_paste_form_shows_the_text_who_can_see_it_and_one_create_button_with_everything_else_folded(): void
    {
        $html = $this->page('/new', 'paste.new', self::form());
        $form = '//form[@id="paste-form" and @data-e2e and @data-content-max="1572864" and @action="http://127.0.0.1/new"]';
        $this->assertSame(1, self::nodes($html, $form));
        $this->assertSame(1, self::nodes($html, $form.'//textarea[@id="content" and @name="content" and @dir="ltr" and @autofocus]'));
        $this->assertSame(['anyone with the link', 'everyone', 'only me'], self::texts($html, '//fieldset[@data-who]//span[@class="card-name"]'));
        $this->assertSame(1, self::nodes($html, '//fieldset[@data-who]//input[@value="public" and @checked and not(@disabled)]'));
        $this->assertSame(1, self::nodes($html, '//fieldset[@data-who]//input[@value="unlisted" and @disabled]'));
        $this->assertSame(1, self::nodes($html, '//fieldset[@data-who]//input[@value="private" and @disabled and @data-who-guest]'));
        $this->assertSame(1, self::nodes($html, '//fieldset[@data-who]//a[@href="http://127.0.0.1/login/back/new" and text()="sign in to keep a paste just for you"]'));
        $this->assertSame(1, self::nodes($html, '//p[@data-who-nojs]'));
        $this->assertSame(1, self::nodes($html, '//details[@id="options" and contains(@class, "more") and not(@open)]'));
        $this->assertSame(1, self::nodes($html, '//button[contains(@class, "primary")]'));
        $this->assertLessThan(mb_strpos($html, 'class="btn primary"'), mb_strpos($html, 'id="options"'));
        $this->assertSame(['up to 1.5 MB per paste'], self::texts($html, '//details[@id="options"]//p[@class="hint"]'));
    }

    public function test_protections_are_disabled_until_the_browser_can_encrypt_and_passwords_are_never_named(): void
    {
        $html = $this->page('/new', 'paste.new', self::form());
        $this->assertSame(1, self::nodes($html, '//input[@type="checkbox" and @name="burn_after_read" and @data-protect and @disabled]'));
        $this->assertSame(1, self::nodes($html, '//input[@type="checkbox" and @data-protect="views" and @disabled and not(@name)]'));
        $this->assertSame(1, self::nodes($html, '//div[@data-views-row and @hidden]/input[@name="max_views" and @disabled and @min="1" and @max="1000"]'));
        $this->assertSame(1, self::nodes($html, '//input[@type="checkbox" and @data-protect="password" and @disabled and not(@name)]'));
        $this->assertSame(2, self::nodes($html, '//div[@data-password-row and @hidden]/input[@type="password" and not(@name)]'));
        $this->assertSame(0, self::nodes($html, '//input[@type="password" and @name]'));
        $this->assertSame(1, self::nodes($html, '//label[@data-comments-row]/input[@name="comments_enabled" and @checked]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-banner-insert and @data-banner-source="#title" and @data-banner-target="#content" and @hidden]'));
    }

    public function test_errors_open_the_options_and_link_from_one_summary_to_each_field(): void
    {
        $html = $this->page('/new', 'paste.new', self::form(['max_views' => '0'], ['fieldErrors' => ['max_views' => ['invalid'], 'content' => ['required']]]));
        $this->assertSame(1, self::nodes($html, '//div[@id="form-errors" and @role="alert" and @tabindex="-1"]'));
        $this->assertSame(['#content', '#max_views'], array_map(static fn (string $href): string => $href, self::texts($html, '//div[@id="form-errors"]//a/@href')));
        $this->assertSame(1, self::nodes($html, '//details[@id="options" and @open]'));
        $this->assertSame(1, self::nodes($html, '//textarea[@id="content" and @aria-invalid="true" and not(@autofocus)]'));
    }

    public function test_signed_in_authors_may_choose_only_me_and_contest_entries_stay_public(): void
    {
        $html = $this->page('/new', 'paste.new', self::form([], ['guest' => false, 'canPrivate' => true]), self::user());
        $this->assertSame(1, self::nodes($html, '//input[@value="private" and @disabled and not(@data-who-guest)]'));
        $this->assertSame(['encrypted, only you can open it when signed in'], self::texts($html, '//input[@value="private"]/../span[@class="card-hint"]'));
        $contest = $this->page('/new', 'paste.new', self::form([], ['guest' => false, 'canPrivate' => true, 'contest' => ['week' => '2026-w45', 'theme' => 'rain']]), self::user());
        $this->assertSame(1, self::nodes($contest, '//form[@data-contest-entry="2026-w45"]'));
        $this->assertSame(0, self::nodes($contest, '//p[@data-who-nojs]'));
        $this->assertSame(['contest entries are public.'], self::texts($contest, '//fieldset[@data-who]/p[@class="who-note" and not(@data-who-note)]'));
    }

    public function test_edit_forms_lock_the_side_a_paste_is_on_and_offer_a_copy_instead(): void
    {
        $public = self::meta(['owner_id' => self::OWNER, 'owner_name' => 'zoe_writes']);
        $data = static fn ($paste): array => ['paste' => $paste, 'values' => ['title' => 'grocery list', 'content' => 'eggs', 'message' => ''], 'fieldErrors' => [], 'retryAfter' => null,
            'displays' => ['auto', 'text', 'code'], 'syntaxes' => ['python' => 'Python'], 'expiries' => ['10m', '1h'], 'contentMax' => 1_048_576, 'fieldsMeta' => [],
            'visibilities' => ['public', 'unlisted', 'private'], 'formToken' => str_repeat('e', 43), 'baseRevision' => 1, 'conflict' => null, 'conflictBase' => null,
            'conflictDiff' => null, 'envelope' => null, 'noindex' => true, 'cryptoWorker' => false];
        $html = $this->page('/p/'.self::ID.'/edit', 'paste.edit', $data($public), self::user());
        $this->assertSame(0, self::nodes($html, '//fieldset[@data-who]'));
        $this->assertSame(1, self::nodes($html, '//fieldset[@data-who-edit="public"]//input[@value="public" and @checked and not(@disabled)]'));
        $this->assertSame(2, self::nodes($html, '//fieldset[@data-who-edit="public"]//input[@disabled]'));
        $this->assertSame(1, self::nodes($html, '//button[@form="make-copy"]'));
        $this->assertSame(1, self::nodes($html, '//form[@id="make-copy" and @hidden and @action="http://127.0.0.1/p/'.self::ID.'/fork"]'));
        $this->assertSame(['[ save changes ]'], self::texts($html, '//button[contains(@class, "primary")]'));
        $this->assertSame(1, self::nodes($html, '//input[@id="message" and @name="message"]'));
        $this->assertSame(1, self::nodes($html, '//select[@id="expiry"]/option[@value="keep" and @selected]'));

        $protected = self::meta(['owner_id' => self::OWNER, 'owner_name' => 'zoe_writes', 'visibility' => 'unlisted', 'encrypted' => true, 'kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => [], 'e2e' => ['v' => 2, 'id' => str_repeat('A', 43), 'mode' => 'key']]);
        $html = $this->page('/p/'.self::ID.'/edit', 'paste.edit', $data($protected), self::user());
        $this->assertSame(1, self::nodes($html, '//form[@data-e2e-edit]'));
        $this->assertSame(1, self::nodes($html, '//fieldset[@data-who-edit="protected"]//input[@value="public" and @disabled]'));
        $this->assertSame(1, self::nodes($html, '//button[@data-publish-copy and @hidden]'));
        $this->assertSame(0, self::nodes($html, '//textarea[@name]'));
        $this->assertSame(0, self::nodes($html, '//input[@id="title" and @name]'));
        $this->assertSame(0, self::nodes($html, '//input[@type="radio" and @name="display"]'));
        $this->assertSame(3, self::nodes($html, '//input[@type="radio" and @data-e2e-display]'));
        $this->assertSame(0, self::nodes($html, '//input[@id="message"]'));
    }

    public function test_the_home_page_carries_the_same_form_with_defaults_and_no_draft_of_its_own(): void
    {
        $paste = self::meta();
        $html = $this->page('/', 'home', ['home' => new DiscoverHome([$paste], [], [], ['week' => '2026-w45', 'theme' => 'rain', 'state' => 'entry', 'closesAt' => null]), 'staffNotes' => [], 'contentMax' => 524_288,
            'powRequired' => false, 'expiries' => ['1M'], 'formToken' => str_repeat('h', 43), 'challenge' => null]);
        $this->assertSame(['paste text, get a link, share it. no account needed.'], self::texts($html, '//p[@class="home-intro"]'));
        foreach (['title' => '', 'expiry' => '', 'display' => 'auto', 'syntax' => 'auto', 'comments_enabled' => '1', 'encrypted' => '0'] as $name => $value) {
            $this->assertSame(1, self::nodes($html, '//form[@id="paste-form"]/input[@type="hidden" and @name="'.$name.'" and @value="'.$value.'"]'), $name);
        }
        $this->assertSame(0, self::nodes($html, '//textarea[@autofocus]'));
        $this->assertSame(1, self::nodes($html, '//header[contains(@class, "full")]'));
        $this->assertSame(['grocery list'], self::texts($html, '//section[@aria-labelledby="recent"]//a[@class="t" and @data-peek="'.self::ID.'"]'));
        $this->assertSame(['nothing is trending yet.'], self::texts($html, '//section[@aria-labelledby="trending"]//div[@class="empty-box"]/p'));
        $this->assertSame(0, self::nodes($html, '//section[@aria-labelledby="best"]'));
        $this->assertSame(1, self::nodes($html, '//p[@class="contest-line"]/a[@href="http://127.0.0.1/contest"]'));
    }
}
