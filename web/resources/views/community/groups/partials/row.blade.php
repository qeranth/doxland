@use('App\View\Format')
@use('App\View\When')
<li data-group-row data-gid="{{ $rowGroup->gid }}" data-family="{{ $rowGroup->family }}" data-epoch="{{ $rowGroup->epoch }}" data-state-version="{{ $rowGroup->stateVersion }}" @class(['dm-unread' => $rowGroup->unread && ! $rowGroup->muted])>
<a class="t grp-row" href="{{ $rowGroup->url() }}"><span class="grp-av" aria-hidden="true" data-group-avatar></span>@if ($rowGroup->label() !== null)<bdi>{{ __('community.groups.crew_chat') }}</bdi> <span class="crew-tag" dir="ltr">{{ $rowGroup->label() }}</span>@else<bdi data-group-name>{{ __('community.groups.untitled') }}</bdi>@endif @if ($rowGroup->unread && ! $rowGroup->muted)<span class="dm-unread-tag">{{ __('community.groups.unread') }}</span>@endif</a>
<p class="m">@if ($rowGroup->activity !== null)<bdi>{{ When::html($rowGroup->activity) }}</bdi>@endif<bdi>{{ trans_choice('community.groups.members_count', $rowGroup->members, ['count' => Format::number($rowGroup->members)]) }}</bdi></p>
</li>
