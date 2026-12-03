<?php

declare(strict_types=1);

namespace Tests\Feature\View;

use App\View\PasteActions;
use Tests\Feature\View\Concerns\RendersPages;
use Tests\TestCase;

final class PasteActionsTest extends TestCase
{
    use RendersPages;

    public function test_a_guest_reading_an_anonymous_public_paste_gets_copy_share_download_and_may_delete_with_the_code(): void
    {
        $actions = PasteActions::for(self::meta(), self::viewerOf(['can_delete' => true, 'can_fork' => true]), self::plainDocument(['eggs']), 'auto', false);
        $this->assertSame(['copy', 'share', 'download'], $actions->row);
        $this->assertSame(['raw', 'fork', 'about'], $actions->menu);
        $this->assertSame(['report', 'delete'], $actions->last);
        $this->assertNull($actions->toggle);
    }

    public function test_nobody_but_the_owner_sees_delete_on_a_paste_with_an_author(): void
    {
        $owned = self::meta(['owner_id' => self::OWNER, 'owner_name' => 'zoe_writes']);
        foreach ([['can_delete' => true], ['can_delete' => true, 'is_staff' => true], ['can_delete' => false]] as $viewer) {
            $actions = PasteActions::for($owned, self::viewerOf($viewer), null, 'auto', false);
            $this->assertNotContains('delete', [...$actions->row, ...$actions->menu, ...$actions->last], json_encode($viewer, JSON_THROW_ON_ERROR));
        }
        $owner = PasteActions::for($owned, self::viewerOf(['is_owner' => true, 'can_delete' => true, 'can_edit' => true, 'can_report' => false]), null, 'auto', false);
        $this->assertSame(['delete'], $owner->last);
    }

    public function test_the_owner_edits_from_the_row_and_finds_download_versions_save_and_collections_in_the_menu(): void
    {
        $paste = self::meta(['owner_id' => self::OWNER, 'owner_name' => 'zoe_writes', 'revision' => 3, 'updated_at' => '2026-11-04T11:00:00Z', 'revision_changes' => ['content']]);
        $viewer = self::viewerOf(['is_owner' => true, 'can_edit' => true, 'can_fork' => true, 'can_bookmark' => true, 'can_collect' => true, 'can_delete' => true, 'can_report' => false]);
        $actions = PasteActions::for($paste, $viewer, null, 'auto', false);
        $this->assertSame(['copy', 'share', 'edit'], $actions->row);
        $this->assertSame(['raw', 'download', 'fork', 'history', 'save', 'collect', 'about'], $actions->menu);
        $this->assertSame(['delete'], $actions->last);
        $first = PasteActions::for(self::meta(['owner_id' => self::OWNER, 'owner_name' => 'zoe_writes']), $viewer, null, 'auto', false);
        $this->assertNotContains('history', $first->menu);
    }

    public function test_a_signed_in_reader_saves_and_collects_after_edit_a_copy_and_staff_get_the_moderation_link_before_the_rule(): void
    {
        $actions = PasteActions::for(self::meta(), self::viewerOf(['can_fork' => true, 'can_bookmark' => true, 'can_collect' => true, 'is_staff' => true]), null, 'auto', false);
        $this->assertSame(['raw', 'fork', 'save', 'collect', 'about', 'moderate'], $actions->menu);
        $this->assertSame(['report'], $actions->last);
    }

    public function test_protected_pastes_never_offer_the_raw_text_and_download_in_the_browser(): void
    {
        foreach ([['visibility' => 'unlisted', 'encrypted' => true], ['visibility' => 'private', 'encrypted' => true]] as $overrides) {
            $paste = self::meta($overrides + ['kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => []]);
            $actions = PasteActions::for($paste, self::viewerOf(['is_owner' => true, 'can_edit' => true, 'can_delete' => true]), null, 'auto', false);
            $this->assertNotContains('raw', $actions->menu);
            $this->assertTrue($actions->has('download'));
            $this->assertSame('code', $actions->toggle);
        }
    }

    public function test_pastes_that_delete_themselves_offer_neither_raw_text_nor_a_download(): void
    {
        $burn = self::meta(['visibility' => 'unlisted', 'encrypted' => true, 'burn_after_read' => true, 'kind' => null, 'lang' => null, 'dir' => null, 'discoverable' => false, 'reactions' => []]);
        $actions = PasteActions::for($burn, self::viewerOf(), null, 'auto', false);
        $this->assertFalse($actions->has('raw'));
        $this->assertFalse($actions->has('download'));
        $this->assertSame(['copy'], PasteActions::for($burn, self::viewerOf(['can_delete' => true]), null, 'auto', true)->row);
        $this->assertSame([], PasteActions::for($burn, self::viewerOf(['can_delete' => true]), null, 'auto', true)->last);
    }

    public function test_the_code_view_toggle_follows_the_engine_and_the_display(): void
    {
        $viewer = self::viewerOf();
        $this->assertNull(PasteActions::for(self::meta(), $viewer, self::plainDocument(['eggs', 'bread']), 'auto', false)->toggle);
        $this->assertSame('code', PasteActions::for(self::meta(['kind' => 'code']), $viewer, self::plainDocument(['x = 1'], 'code'), 'auto', false)->toggle);
        $this->assertSame('code', PasteActions::for(self::meta(['kind' => 'mixed']), $viewer, self::plainDocument(['text'], 'mixed'), 'auto', false)->toggle);
        $coded = PasteActions::for(self::meta(['kind' => 'code']), $viewer, self::plainDocument(['x = 1'], 'code'), 'code', false);
        $this->assertSame('text', $coded->toggle);
        $this->assertContains('wrap', $coded->menu);
        $this->assertContains('numbers', $coded->menu);
        $this->assertSame('code', PasteActions::for(self::meta(['display' => 'code', 'syntax' => 'python']), $viewer, null, 'text', false)->toggle);
    }
}
