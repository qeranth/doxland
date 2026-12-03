<?php

declare(strict_types=1);

use App\Api\Gateway;
use App\Api\V1\AccountController;
use App\Api\V1\EventsController;
use App\Api\V1\MetaController;
use App\Api\V1\PreferencesController;
use App\Api\V1\RankController;
use App\Api\V1\SessionController;
use Illuminate\Support\Facades\Route;

Route::get('/config', [MetaController::class, 'config'])->name('getConfig');

Route::get('/session', [SessionController::class, 'show'])->name('getSession');
Route::post('/session', [SessionController::class, 'store'])->name('createSession');
Route::post('/session/two-factor', [SessionController::class, 'twoFactor'])->name('confirmSessionTwoFactor');
Route::post('/session/reauth', [SessionController::class, 'reauth'])->name('reauthSession');
Route::delete('/session', [SessionController::class, 'destroy'])->name('deleteSession');

Route::get('/me/preferences', [PreferencesController::class, 'show'])->name('getPreferences');
Route::put('/me/preferences', [PreferencesController::class, 'update'])->name('updatePreferences');
Route::get('/me/security', [AccountController::class, 'security'])->name('getSecurity');
Route::put('/me/password', [AccountController::class, 'password'])->name('changePassword');
Route::get('/me/sessions', [AccountController::class, 'sessions'])->name('listSessions');
Route::delete('/me/sessions/{uuid}', [AccountController::class, 'revokeSession'])->name('revokeSession');
Route::post('/me/sessions/revoke-others', [AccountController::class, 'revokeOthers'])->name('revokeOtherSessions');
Route::post('/me/sessions/revoke-all', [AccountController::class, 'revokeAll'])->name('revokeAllSessions');
Route::get('/me/keyring/wrap', [AccountController::class, 'keyringWrap'])->name('getKeyringWrap');
Route::get('/me/rank', [RankController::class, 'show'])->name('getMyRank');
Route::get('/ranks/orders/{ref}', [RankController::class, 'order'])->name('getOrder');

Route::post('/events/tokens', [EventsController::class, 'token'])->name('createEventToken');

Route::any('/{rest}', Gateway::class)->where('rest', '.+')->name('gateway');
