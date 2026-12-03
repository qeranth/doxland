@php
    $group = ($short ?? false) === true ? 'admin.pastes.marks.' : 'admin.pastes.props.';
    $props = array_keys(array_filter([
        'bio' => $paste->purpose === 'bio',
        'pinned' => $paste->pinned,
        'encrypted' => $paste->encrypted,
        'password' => $paste->hasPassword,
        'burn' => $paste->burnAfterRead,
        'comments_off' => ! $paste->commentsEnabled,
    ]));
@endphp
@if ($props !== [])
<span class="props">@foreach ($props as $prop) <span class="tag">[{{ __($group.$prop) }}]</span>@endforeach</span>
@elseif (($short ?? false) !== true)
<span class="meta">{{ __('admin.pastes.props.none') }}</span>
@endif
