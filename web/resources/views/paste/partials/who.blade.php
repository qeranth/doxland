@php
    $whoMode = in_array($whoMode ?? null, ['create', 'public', 'protected'], true) ? $whoMode : 'create';
    $whoChoice = in_array($who ?? null, ['public', 'unlisted', 'private', 'crew'], true) ? $who : 'public';
    $whoGuest = ($canPrivate ?? false) !== true;
    $whoContest = ($contest ?? null) !== null;
    $whoCrew = isset($crew) && is_array($crew) && is_string($crew['tag'] ?? null) && preg_match('/\A[a-z][a-z0-9]{1,4}\z/', $crew['tag']) === 1 && ! $whoGuest ? $crew : null;
    $whoCrewTag = $whoCrew !== null ? '<'.mb_strtoupper($whoCrew['tag']).'>' : '';
    $whoCrewReady = $whoCrew !== null && ($whoCrew['can_members'] ?? false) === true;
    $whoCrewPublic = $whoCrew !== null && ($whoCrew['public'] ?? false) === true;
    $whoErrors = $whoErrors ?? [];
    $whoCards = [
        'unlisted' => ['name' => __('public.new.who_link'), 'hint' => __('public.new.who_link_hint'), 'protected' => true],
        'public' => ['name' => __('public.new.who_public'), 'hint' => __('public.new.who_public_hint'), 'protected' => false],
        'private' => ['name' => __('public.new.who_me'), 'hint' => $whoGuest ? null : __('public.new.who_me_hint'), 'protected' => true],
    ];
@endphp
<fieldset class="who" @if ($whoMode === 'create') data-who @else data-who-edit="{{ $whoMode }}" @endif @if ($whoErrors !== []) aria-describedby="visibility-error" @endif @if ($whoCrew !== null) data-crew data-tag="{{ $whoCrew['tag'] }}" data-id="{{ is_string($whoCrew['id'] ?? null) ? $whoCrew['id'] : '' }}" data-role="{{ is_string($whoCrew['role'] ?? null) ? $whoCrew['role'] : 'member' }}" data-epoch="{{ is_int($whoCrew['epoch'] ?? null) ? $whoCrew['epoch'] : 0 }}" @if (! $whoCrewReady) data-rotation-due="1" @endif @if (is_string($whoCrew['root'] ?? null)) data-root="{{ $whoCrew['root'] }}" @endif @endif>
<legend>{{ __('public.new.who') }}</legend>
<div class="cards">
@foreach ($whoCards as $whoValue => $whoCard)
@php
    $whoDisabled = match ($whoMode) {
        'create' => $whoCard['protected'] || ($whoContest && $whoValue !== 'public') || ($whoValue === 'private' && $whoGuest),
        'public' => $whoCard['protected'],
        'protected' => ! $whoCard['protected'],
    };
@endphp
<label class="card"><input type="radio" name="visibility" value="{{ $whoValue }}" @checked($whoChoice === $whoValue) @disabled($whoDisabled) @if ($whoValue === 'private' && $whoGuest) data-who-guest @endif @if ($loop->first) id="visibility" @endif><span class="card-name">{{ $whoCard['name'] }}</span><span class="card-hint">@if ($whoCard['hint'] !== null){{ $whoCard['hint'] }}@else<a href="{{ route('login.back', ['path' => 'new']) }}">{{ __('public.new.who_me_guest') }}</a>@endif</span></label>
@endforeach
@if ($whoCrew !== null && $whoMode !== 'public' && ! $whoContest)
<label class="card"><input type="radio" name="visibility" value="crew" @checked($whoChoice === 'crew') @disabled(! $whoCrewReady || $whoMode === 'create') data-who-crew data-crew-ready="{{ $whoCrewReady ? '1' : '0' }}"><span class="card-name">{{ __('public.who.crew', ['tag' => $whoCrewTag]) }}</span><span class="card-hint" data-crew-hint="{{ __('public.who.crew_hint') }}">{{ $whoCrewReady ? __('public.who.crew_hint') : __('public.crew.waiting_key') }}</span></label>
@endif
</div>
@if ($whoCrew !== null && $whoMode !== 'protected')
<label class="check who-crew-public"><input type="hidden" name="crew_public" value="0"><input type="checkbox" name="crew_public" value="1" @checked($whoCrewPublic) data-who-crew-public>{{ __('public.who.crew_public', ['tag' => $whoCrewTag]) }}</label>
@endif
<x-field-error id="visibility-error" :messages="$whoErrors" />
@if ($whoMode === 'public')
<p class="who-note">{{ __('public.edit.to_protected') }} <button type="submit" form="make-copy" class="linkish">[&nbsp;{{ __('public.edit.make_copy') }}&nbsp;]</button></p>
@elseif ($whoMode === 'protected')
<p class="who-note">{{ __('public.edit.to_public') }} <button type="button" class="linkish" data-publish-copy hidden>[&nbsp;{{ __('public.edit.publish_copy') }}&nbsp;]</button></p>
@elseif ($whoContest)
<p class="who-note">{{ __('public.new.contest_public') }}</p>
@else
<p class="hint" data-who-nojs>{{ __('public.new.nojs') }}</p>
@endif
<p class="who-note" data-who-note role="status" aria-live="polite" hidden></p>
</fieldset>
