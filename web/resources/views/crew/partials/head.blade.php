@use('App\View\Crews')
@use('App\View\Format')
@use('App\View\When')
@php
    $crewRole = Crews::role($viewer ?? null);
    $crewStaff = auth()->user()?->isStaff() === true;
    $crewManager = in_array($crewRole, ['owner', 'admin'], true);
    $crewShowText = ! $crewView->checking() || $crewManager || $crewStaff;
    $crewViewer = $viewer ?? null;
    $crewFlag = static fn (string $flag): bool => Crews::flag($crewViewer, $flag);
    $crewSignedIn = auth()->check();
@endphp
<div class="crew-head" data-crew data-tag="{{ $crewView->tag() }}" data-id="{{ $crewView->id }}" data-role="{{ $crewRole ?? '' }}" data-epoch="{{ is_int(data_get($crewViewer, 'epoch')) ? data_get($crewViewer, 'epoch') : 0 }}" @if ($crewFlag('rotation_due')) data-rotation-due="1" @endif>
<h2>@if ($crewShowText && $crewView->name() !== null)<bdi dir="auto">{{ $crewView->name() }}</bdi> @endif<span class="crew-tag" dir="ltr">{{ $crewView->label() }}</span></h2>
<p class="meta">{{ trans_choice('public.crew.members_count', $crewView->members, ['count' => Format::number($crewView->members)]) }}@if ($crewView->since !== null) · {{ __('public.crew.since', ['date' => When::date($crewView->since)]) }}@endif</p>
@if ($crewView->checking() && ($crewManager || $crewStaff))
<x-notice type="info">{{ __('public.crew.checking') }}</x-notice>
@endif
@if ($crewShowText && $crewView->description() !== '')
<div class="crew-desc" dir="auto" data-user-content>{{ $crewView->description() }}</div>
@endif
<div class="actions crew-acts">
@if ($crewRole === null && $crewFlag('invited'))
<form method="post" action="{{ $crewView->url('/join') }}">@csrf<x-button :primary="true">{{ __('public.crew.join') }}</x-button></form>
@elseif ($crewRole === null && $crewFlag('requested'))
<span class="meta">{{ __('public.crew.asked') }}</span>
@elseif ($crewRole === null && $crewFlag('can_ask'))
<form method="post" action="{{ $crewView->url('/ask') }}">@csrf<x-button :primary="true">{{ __('public.crew.ask') }}</x-button></form>
@elseif ($crewRole === null && $crewView->policy === 'invite')
<span class="meta">{{ __('public.crew.invite_only') }}</span>
@elseif ($crewRole === null && ! $crewSignedIn && $crewView->policy === 'anyone')
<a class="btn primary" href="{{ route('login.back', ['path' => 'crew/'.$crewView->tag()]) }}">[&nbsp;{{ __('public.crew.ask') }}&nbsp;]</a>
@endif
<x-menu :label="__('common.menu.more')">
@if ($crewManager)
<li><a href="{{ $crewView->url('/members') }}">{{ __('community.crews.invites') }}</a></li>
<li><a href="{{ $crewView->url('/settings') }}">{{ __('community.crews.settings') }}</a></li>
@endif
<li><a href="{{ $crewView->url('/report') }}">{{ __('public.crew.report') }}</a></li>
@if ($crewRole === 'admin' || $crewRole === 'member')
<li class="sep" role="separator"></li>
<li><form method="post" action="{{ $crewView->url('/leave') }}">@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('community.crews.leave_confirm', ['tag' => $crewView->label()]) }}">{{ __('public.crew.leave') }}</button></form></li>
@elseif ($crewRole === 'owner')
<li class="sep" role="separator"></li>
<li><a href="{{ $crewView->url('/settings') }}#ownership">{{ __('public.crew.leave') }}<span class="sub">{{ __('community.crews.owner_leave') }}</span></a></li>
@endif
</x-menu>
</div>
@if ($crewManager && $crewFlag('rotation_due'))
<p class="hint">{{ __('public.crew.removed_note') }}</p>
@endif
@if ($crewRole !== null)
<p class="meta" role="status" data-crew-line="rotating" hidden>{{ __('public.crew.rotating') }}</p>
<p class="meta" role="status" data-crew-line="waiting_admin" hidden>{{ __('public.crew.waiting_admin') }}</p>
@endif
<x-tabs class="crew-tabs" set="crew" :label="__('common.names.crew_label', ['tag' => mb_strtoupper($crewView->tag())])" :items="array_values(array_filter([
    ['label' => __('public.crew.tabs.pastes'), 'url' => $crewView->url(), 'current' => ($crewTab ?? 'pastes') === 'pastes'],
    ['label' => __('public.crew.tabs.members'), 'url' => $crewView->url('/members'), 'current' => ($crewTab ?? 'pastes') === 'members'],
    $crewRole !== null && config('doxland.messages') !== 'off' ? ['label' => __('public.crew.tabs.chat'), 'url' => $crewView->url('/chat'), 'current' => ($crewTab ?? 'pastes') === 'chat'] : null,
]))" />
</div>
