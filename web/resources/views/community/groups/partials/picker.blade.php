@use('App\View\Groups')
@use('App\View\NameRef')
@use('App\View\Rows')
@php
    $pickerRows = [];
    foreach (array_slice(Rows::items($pickerFriends ?? []), 0, Groups::PICKER_MAX) as $pickerFriend) {
        $pickerRef = NameRef::from($pickerFriend);
        if ($pickerRef !== null) {
            $pickerRows[] = $pickerRef;
        }
    }
@endphp
@if ($pickerRows === [])
<p class="meta">{{ $pickerEmpty }}</p>
@elseif ($pickerMode === 'check')
<ul class="acct-rows grp-pick" data-group-picker>
@foreach ($pickerRows as $pickerRef)
<li><label class="check"><input type="checkbox" value="{{ $pickerRef->username }}" data-group-friend><x-name :user="$pickerRef" context="list" :link="false" /></label></li>
@endforeach
</ul>
@else
<ul class="acct-rows grp-pick" data-group-picker>
@foreach ($pickerRows as $pickerRef)
<li class="acct-line"><span><x-name :user="$pickerRef" context="list" /></span>
<button type="button" class="linkish" data-{{ $pickerMode }}="{{ $pickerRef->username }}"><span class="w-set"><span>[&nbsp;{{ $pickerLabels[0] }}&nbsp;]</span><span aria-hidden="true">[&nbsp;{{ $pickerLabels[1] }}&nbsp;]</span></span></button></li>
@endforeach
</ul>
@endif
