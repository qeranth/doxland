<?php

declare(strict_types=1);

namespace Tests\Feature\Round10;

use App\Api\Operation;
use App\Api\OperationTable;
use App\Api\RateClasses;
use Illuminate\Routing\Route as RoutingRoute;
use Illuminate\Support\Facades\Route;
use RecursiveDirectoryIterator;
use RecursiveIteratorIterator;
use SplFileInfo;
use Tests\TestCase;

final class ApiLayersTest extends TestCase
{
    /** @return array<string, string> */
    private static function sources(string $directory): array
    {
        $out = [];
        foreach (new RecursiveIteratorIterator(new RecursiveDirectoryIterator(app_path($directory))) as $file) {
            if ($file instanceof SplFileInfo && $file->isFile() && $file->getExtension() === 'php') {
                $out[$file->getPathname()] = (string) file_get_contents($file->getPathname());
            }
        }

        return $out;
    }

    public function test_every_api_route_is_a_web_operation_and_every_web_operation_has_its_route(): void
    {
        $table = new OperationTable;
        $routed = [];
        foreach (Route::getRoutes()->getRoutes() as $route) {
            $name = $route->getName();
            if (! $route instanceof RoutingRoute || ! is_string($name) || ! str_starts_with($name, 'api.') || $name === 'api.gateway') {
                continue;
            }
            $operation = $table->get(mb_substr($name, 4));
            $this->assertInstanceOf(Operation::class, $operation, $name.' names no documented operation');
            $this->assertSame('web', $operation->owner, $name);
            $this->assertSame($operation->path, '/'.$route->uri(), $name);
            $this->assertContains($operation->method, $route->methods(), $name);
            $routed[$operation->id] = true;
        }
        foreach ($table->all() as $operation) {
            if ($operation->owner === 'web') {
                $this->assertArrayHasKey($operation->id, $routed, $operation->id.' has no route');
            }
        }
        $gateway = Route::getRoutes()->getByName('api.gateway');
        $this->assertInstanceOf(RoutingRoute::class, $gateway);
        $this->assertSame('api/v1/{rest}', $gateway->uri());
    }

    public function test_the_api_layer_renders_no_views_and_page_controllers_never_reach_into_it(): void
    {
        foreach (self::sources('Api') as $path => $code) {
            foreach (['view(', 'Illuminate\View', 'Blade', 'App\View\\'] as $forbidden) {
                $this->assertStringNotContainsString($forbidden, $code, $path);
            }
            if (! str_ends_with($path, '/Gateway.php')) {
                $this->assertStringNotContainsString('CoreClient', $code, $path);
            }
        }
        foreach (self::sources('Http/Controllers') as $path => $code) {
            $this->assertStringNotContainsString('App\Api\\', $code, $path);
        }
    }

    public function test_every_operation_declares_a_known_principal_step_up_and_rate_class(): void
    {
        foreach ((new OperationTable)->all() as $operation) {
            $this->assertNotSame([], $operation->auth, $operation->id);
            $this->assertMatchesRegularExpression('/\A[a-z][a-z0-9_]{1,31}\z/', $operation->rateClass, $operation->id);
            if ($operation->owner === 'web') {
                $this->assertNotContains('key', $operation->auth, $operation->id.': web refuses Authorization, so API keys never reach it');
                $this->assertArrayHasKey($operation->rateClass, RateClasses::CLASSES, $operation->id);
            }
            if ($operation->role !== null) {
                $this->assertSame(['session'], $operation->auth, $operation->id);
            }
        }
    }

    public function test_operations_whose_pages_need_a_fresh_reauthentication_need_it_too(): void
    {
        $pages = [
            'crew.transfer' => 'transferCrew',
            'crew.delete' => 'deleteCrew',
            'account.api_keys.store' => 'createApiKey',
            'account.api_keys.revoke' => 'revokeApiKey',
            'account.collections.destroy' => 'deleteCollection',
            'account.password.update' => 'changePassword',
            'account.sessions.revoke' => 'revokeSession',
            'account.sessions.revoke_others' => 'revokeOtherSessions',
            'account.sessions.revoke_all' => 'revokeAllSessions',
            'admin.collections.remove' => 'staffRemoveCollection',
            'admin.pastes.purge' => 'staffPurgePaste',
            'admin.pastes.block' => 'staffBlockPaste',
            'admin.pastes.ban_creator' => 'staffBanPasteCreator',
            'admin.users.ban' => 'staffAddBan',
            'admin.users.unban' => 'staffLiftBansOfSubject',
            'admin.bans.lift' => 'staffLiftBan',
            'admin.blocklist.store' => 'staffAddBlocklist',
            'admin.blocklist.destroy' => 'staffDeleteBlocklist',
            'admin.jobs.retry' => 'staffRetryJob',
            'admin.users.badges.revoke' => 'staffRevokeBadge',
            'admin.groups.close' => 'staffCloseGroup',
            'admin.users.groups' => 'staffSuspendGroups',
        ];
        $table = new OperationTable;
        foreach ($pages as $name => $id) {
            $route = Route::getRoutes()->getByName($name);
            $this->assertInstanceOf(RoutingRoute::class, $route, $name);
            $this->assertContains('doxland.reauth', $route->gatherMiddleware(), $name);
            $operation = $table->get($id);
            $this->assertInstanceOf(Operation::class, $operation, $id);
            $this->assertSame('reauth', $operation->stepUp, $id.' acts like '.$name.', which needs a fresh reauthentication');
        }
        foreach (['staffRunBulk', 'staffBlockPhoto', 'staffLiftPhotoSuspension'] as $id) {
            $this->assertSame('reauth', $table->get($id)?->stepUp, $id);
        }
    }
}
