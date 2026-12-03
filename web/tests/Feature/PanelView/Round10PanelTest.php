<?php

declare(strict_types=1);

namespace Tests\Feature\PanelView;

use App\Core\Data\PhotoReview;
use Carbon\CarbonImmutable;
use DOMDocument;
use DOMXPath;
use Illuminate\Support\Facades\File;
use Tests\Feature\PanelView\Concerns\RendersPanels;
use Tests\TestCase;

final class Round10PanelTest extends TestCase
{
    use RendersPanels;

    private const CARET = '<span class="caret" aria-hidden="true">v</span>';

    private const COMPOSER_HOOKS = [
        '//form[@data-dm-compose]/ul[@data-dm-tiles and contains(@class, "dm-tiles")]/following-sibling::div[@class="dm-row"]',
        '//div[@class="dm-row"]/input[@type="file" and @data-dm-photos-input and @multiple and @tabindex="-1"]',
        '//div[@class="dm-row"]/textarea[@id="dm-text" and @data-dm-text and @rows="1" and @maxlength="4000" and contains(@class, "dm-field")]',
        '//div[@class="dm-row"]/button[@type="submit" and @data-dm-send and @disabled]/span[@class="w-set"]',
        '//form[@data-dm-compose]/p[@class="dm-foot"]/span[@data-dm-status and @role="status"]',
        '//form[@data-dm-compose]/p[@class="dm-foot"]/span[@data-dm-left and @hidden]',
    ];

    /** @param list<string> $shown */
    private function composer(bool $photos, array $shown = []): string
    {
        return $this->render('community.messages.partials.composer', [
            'composeLines' => ['photos_later' => self::HOSTILE, 'devices_full' => 'full'],
            'composeShown' => $shown,
            'composePhotos' => $photos,
            'composeField' => 'message',
            'composeQueued' => 'zoe_writes',
        ]);
    }

    private static function xpath(string $html): DOMXPath
    {
        $doc = new DOMDocument;
        $doc->loadHTML('<?xml encoding="utf-8"?><body>'.$html.'</body>', LIBXML_NOERROR | LIBXML_NOWARNING);

        return new DOMXPath($doc);
    }

    private static function nodes(string $html, string $query): int
    {
        $nodes = self::xpath($html)->query($query);

        return $nodes === false ? 0 : $nodes->length;
    }

    /** @return list<string> */
    private static function texts(string $html, string $query): array
    {
        $texts = [];
        foreach (self::xpath($html)->query($query) ?: [] as $node) {
            $texts[] = (string) $node->nodeValue;
        }

        return $texts;
    }

    public function test_the_composer_is_one_row_of_add_field_and_send_under_its_tiles(): void
    {
        $html = $this->composer(true);
        foreach (self::COMPOSER_HOOKS as $hook) {
            $this->assertSame(1, self::nodes($html, $hook), $hook);
        }
        $this->assertSame(['btn dm-add', 'dm-field', 'btn primary dm-send'], self::texts($html, '//div[@class="dm-row"]/*[contains(@class, "dm-")]/@class'));
        $this->assertSame(1, self::nodes($html, '//button[@type="button" and @data-dm-photos and @disabled and @aria-label="add photos" and contains(@class, "dm-add")]'));
        $this->assertSame(0, self::nodes($html, '//button[@data-dm-photos and @aria-describedby]'));
        $this->assertStringContainsString('<span class="bk" aria-hidden="true">[&nbsp;</span><span aria-hidden="true">+</span><span class="bk" aria-hidden="true">&nbsp;]</span>', $html);
        $this->assertSame(['send', 'sending', 'sent'], self::texts($html, '//button[@data-dm-send]//span/@data-send-label'));
        $this->assertSame(2, self::nodes($html, '//button[@data-dm-send]//span[@data-send-label and @aria-hidden="true"]'));
        $this->assertSame(2, self::nodes($html, '//p[contains(@class, "dm-line") and @role="status" and @hidden]'));
        $this->assertStringNotContainsString('<img src=x', $html);
    }

    public function test_a_waiting_conversation_names_why_photos_wait_and_shows_its_lines(): void
    {
        $html = $this->composer(false, ['photos_later']);
        $this->assertSame(1, self::nodes($html, '//button[@data-dm-photos and @disabled and @aria-describedby="dm-photos-later"]'));
        $this->assertSame(1, self::nodes($html, '//p[@id="dm-photos-later" and @data-dm-line="photos_later" and not(@hidden)]'));
        $this->assertSame(1, self::nodes($html, '//p[@data-dm-line="devices_full" and @hidden]/a[@href="http://127.0.0.1/account/messages"]'));
        $this->assertStringContainsString('&lt;img src=x onerror=alert(1)&gt;', $html);
    }

    public function test_the_group_picture_picker_keeps_one_width_across_its_labels_and_offers_removal(): void
    {
        $new = $this->render('community.groups.partials.picture', ['pictureShown' => 'add']);
        $settings = $this->render('community.groups.partials.picture', ['pictureShown' => 'change']);
        foreach ([$new, $settings] as $html) {
            $this->assertSame(1, self::nodes($html, '//fieldset[@data-group-picture]/div[@class="grp-pick-row"]/ul[@data-group-picture-tile and @aria-label="picture"]'));
            $this->assertSame(1, self::nodes($html, '//fieldset[@data-group-picture]/input[@type="file" and @data-group-picture-input and not(@multiple)]'));
            $this->assertSame(1, self::nodes($html, '//button[@data-group-picture-remove and @hidden and contains(@class, "danger")]'));
            $this->assertStringContainsString('[&nbsp;remove the picture&nbsp;]', $html);
            $this->assertSame(2, self::nodes($html, '//button[@data-group-picture-add]/span[@class="w-set"]/span[@data-picture-label]'));
        }
        $this->assertSame(1, self::nodes($new, '//span[@data-picture-label="add" and not(@aria-hidden)]'));
        $this->assertSame(1, self::nodes($new, '//span[@data-picture-label="change" and @aria-hidden="true"]'));
        $this->assertSame(1, self::nodes($settings, '//span[@data-picture-label="change" and not(@aria-hidden)]'));
        $this->assertSame(1, self::nodes($settings, '//span[@data-picture-label="add" and @aria-hidden="true"]'));
    }

    public function test_the_account_summary_says_more_on_phones_while_the_staff_summary_names_its_section(): void
    {
        $security = $this->render('account.password', []);
        $this->assertMatchesRegularExpression('#<summary aria-haspopup="true" class="panel-current-narrow"><span\s*><span class="bk" aria-hidden="true">\[&nbsp;</span>more&nbsp;'.preg_quote(self::CARET, '#').'<span class="bk" aria-hidden="true">&nbsp;\]</span></span></summary>#', $security);
        $this->assertStringNotContainsString('panel-narrow-text', $security);
        $staff = $this->render('admin.partials.head', ['section' => 'photos']);
        $this->assertMatchesRegularExpression('#<summary aria-haspopup="true" class="current"><span\s*>\[&nbsp;photos&nbsp;'.preg_quote(self::CARET, '#').'&nbsp;\]</span></summary>#', $staff);
        $this->assertStringNotContainsString('panel-wide-text', $staff);
        $this->assertMatchesRegularExpression('#<nav class="panel-tabs panel-more-row" aria-label="#', $staff);
        $this->assertStringNotContainsString('class="bk"', $staff);
        $this->assertStringContainsString('>[&nbsp;pastes&nbsp;]</a>', $staff);
        $this->assertStringContainsString('<span class="bk" aria-hidden="true">[&nbsp;</span>overview<span class="bk" aria-hidden="true">&nbsp;]</span></a>', $security);
        $this->assertMatchesRegularExpression('#<nav class="panel-tabs" aria-label="#', $security);
    }

    public function test_every_disclosure_and_menu_summary_of_these_pages_turns_its_caret(): void
    {
        $views = [];
        foreach (['account', 'admin', 'community', 'crew', 'ranks', 'components/panel'] as $dir) {
            foreach (File::allFiles(resource_path('views/'.$dir)) as $file) {
                $views[$file->getRelativePathname()] = $file->getContents();
            }
        }
        $carets = 0;
        foreach ($views as $name => $source) {
            $this->assertStringNotContainsString('when-open', $source, $name);
            $this->assertStringNotContainsString('when-closed', $source, $name);
            $this->assertDoesNotMatchRegularExpression('/&nbsp;[v^]&nbsp;\]/', $source, $name);
            $carets += mb_substr_count($source, self::CARET);
        }
        $this->assertGreaterThanOrEqual(12, $carets);
    }

    public function test_every_copy_control_keeps_its_width_when_it_says_copied(): void
    {
        $buttons = 0;
        foreach (['account', 'admin', 'community', 'crew', 'ranks'] as $dir) {
            foreach (File::allFiles(resource_path('views/'.$dir)) as $file) {
                preg_match_all('/<button[^>]*\sdata-copy="[^"]+"[^>]*>(.*?)<\/button>/s', $file->getContents(), $found);
                foreach ($found[1] as $label) {
                    $buttons++;
                    $this->assertMatchesRegularExpression('/\A<span class="w-set"><span data-label="copy">\[&nbsp;\{\{ __\(\'[a-z_.]+\'\) \}\}&nbsp;\]<\/span><span data-label="copied" aria-hidden="true">\[&nbsp;\{\{ __\(\'common\.feedback\.copied\'\) \}\}&nbsp;\]<\/span><\/span>\z/', $label, $file->getRelativePathname());
                }
            }
        }
        $this->assertSame(9, $buttons);
    }

    public function test_a_list_foot_is_rendered_only_when_it_holds_a_pager(): void
    {
        $this->assertStringNotContainsString('list-foot', $this->render('community.friends.index', ['items' => [], 'counts' => [], 'next' => null]));
        $this->assertSame(1, self::nodes($this->render('community.friends.index', ['items' => [], 'counts' => [], 'next' => 'http://127.0.0.1/friends/after/abc']), '//div[@class="list-foot"]/nav[@class="pager"]/a[@rel="next"]'));
        $this->assertStringNotContainsString('list-foot', $this->render('community.groups.index', ['groups' => [], 'next' => null]));
        $this->assertStringNotContainsString('list-foot', $this->render('community.messages.index', ['conversations' => [], 'next' => null]));
    }

    public function test_group_avatars_are_their_own_square_frames(): void
    {
        $views = '';
        foreach (File::allFiles(resource_path('views/community/groups')) as $file) {
            $views .= $file->getContents();
        }
        $this->assertSame(4, mb_substr_count($views, '<span class="grp-av'));
        $this->assertStringNotContainsString('ph-tile-box', $views);
        $this->assertMatchesRegularExpression('/\.grp-av \{[^}]*inline-size: 32px;[^}]*aspect-ratio: 1;[^}]*overflow: hidden;/', File::get(resource_path('css/social.css')));
    }

    public function test_the_staff_photo_queue_frames_every_tile_and_loads_the_first_row_at_once(): void
    {
        $rows = [];
        foreach (range(0, 5) as $position) {
            $rows[] = new PhotoReview(self::paste(), str_repeat('ab', 16), $position, 'review', 'document', 320, 240, '', $position === 5 ? [] : ['display'], CarbonImmutable::parse('2026-11-04T10:00:00Z'), 0);
        }
        $html = $this->render('admin.photos.index', ['items' => $rows, 'next' => null, 'isAdmin' => true]);
        $this->assertSame(5, self::nodes($html, '//li[@class="adm-photo"]/a[@class="adm-ph-tile"]/img[contains(@src, "/display") and @width="320" and @height="240" and @decoding="async"]'));
        $this->assertSame(1, self::nodes($html, '//li[@class="adm-photo"]/a[@class="adm-ph-tile"]/img[contains(@src, "/admin/photos/Ab3dE5gH9jK1/4/display") and @loading="lazy"]'));
        $this->assertSame(0, self::nodes($html, '//img[contains(@src, "/admin/photos/Ab3dE5gH9jK1/3/") and @loading]'));
        $this->assertSame(1, self::nodes($html, '//a[@href="http://127.0.0.1/admin/photos/Ab3dE5gH9jK1/5"]/span[@class="adm-ph-none"]'));
        $this->assertStringNotContainsString('ph-panel', $html);
    }

    public function test_the_new_words_exist_in_both_source_languages_and_the_old_add_photos_key_is_gone(): void
    {
        foreach (['en', 'tr'] as $locale) {
            foreach (['community.messages.photos_add', 'community.groups.picture_remove', 'community.groups.picture_label'] as $key) {
                $this->assertTrue(trans()->hasForLocale($key, $locale), $locale.' lacks '.$key);
            }
            $this->assertFalse(trans()->hasForLocale('community.messages.photos', $locale), $locale.' keeps community.messages.photos');
        }
    }

    public function test_motion_in_these_stylesheets_is_compositor_only_and_never_waits_at_rest(): void
    {
        foreach (['panel', 'account', 'community', 'admin', 'social'] as $file) {
            $css = File::get(resource_path('css/'.$file.'.css'));
            preg_match_all('/(?<![\w-])transition(?:-property)?\s*:\s*([^;]+);/', $css, $transitions);
            foreach ($transitions[1] as $value) {
                foreach (explode(',', $value) as $part) {
                    $property = strtok(trim($part), ' ');
                    $this->assertContains($property, ['opacity', 'transform', 'translate', 'scale', 'rotate', 'clip-path'], $file.'.css transitions '.$property);
                }
            }
            $this->assertDoesNotMatchRegularExpression('/will-change|@keyframes|(?<![\w-])animation\s*:|interpolate-size|transition\s*:\s*(?:all|height|block-size|width|inline-size|color|background)/', $css, $file);
        }
    }

    public function test_phone_rules_keep_the_composer_and_the_panel_menu_stable(): void
    {
        $social = File::get(resource_path('css/social.css'));
        $this->assertMatchesRegularExpression('/\.dm-field \{[^}]*min-block-size: var\(--doxland-touch\);[^}]*max-block-size: calc\(4lh \+ var\(--doxland-touch\)\);[^}]*field-sizing: content;[^}]*resize: none;/', $social);
        $this->assertMatchesRegularExpression('/\.dm-row > \.dm-add \{\s*inline-size: var\(--doxland-touch\);/', $social);
        $this->assertMatchesRegularExpression('/\.dm-row \.bk \{\s*display: none;/', $social);
        $this->assertMatchesRegularExpression('/\.dm-foot \{[^}]*min-block-size: 1lh;/', $social);
        $this->assertMatchesRegularExpression('/\.dm-msg > \.ph-block \{\s*inline-size: min\(75cqi, 320px\);/', $social);
        $this->assertMatchesRegularExpression('/\.dm-msg\[data-mine\]:has\(> \.dm-state\[data-state="failed"\]\)::before \{\s*opacity: 1;/', $social);
        $panel = File::get(resource_path('css/panel.css'));
        $this->assertMatchesRegularExpression('/@media \(max-width: 599\.98px\) \{.*\.panel-tabs \.panel-more-item,\s*\.panel-tabs \.panel-more \{\s*display: contents;/s', $panel);
        $this->assertMatchesRegularExpression('/\.panel-tabs \.tabs > ul \{\s*grid-template-columns: repeat\(2, minmax\(0, 1fr\)\);/', $panel);
        $this->assertMatchesRegularExpression('/\.panel-more-row \.panel-more > summary,\s*\.panel-tabs \.panel-more::details-content \{\s*grid-column: 1 \/ -1;/', $panel);
        $this->assertStringNotContainsString(':has(> .menu[open])', $panel);
        $this->assertMatchesRegularExpression('/\.panel-tabs \.menu-list \{\s*display: block;/', $panel);
        $this->assertMatchesRegularExpression('/\.panel-tabs \.menu-list > li > a \{[^}]*border: 0;[^}]*white-space: normal;/', $panel);
        $this->assertDoesNotMatchRegularExpression('/\.panel-tabs \.tabs li\b/', $panel);
    }
}
