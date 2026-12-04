<script lang="ts">
  import { type SysTrayIcon, SystrayIconAction } from "@seelen-ui/lib/types";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { invoke, SeelenCommand } from "@seelen-ui/lib";
  import { createSortable } from "@dnd-kit/svelte/sortable";
  import { MissingIcon } from "libs/ui/svelte/components/Icon";
  import Icon from "libs/ui/svelte/components/Icon/Icon.svelte";

  interface Props {
    item: SysTrayIcon;
    index: number;
  }

  let { item, index }: Props = $props();

  const sortable = createSortable({
    get id() {
      return item.sessionId;
    },
    get index() {
      return index;
    },
  });

  function onClick(event: MouseEvent, id: string) {
    // prevent be triggered by double click
    if (event.detail === 2) {
      return;
    }

    let action = SystrayIconAction.LeftClick;

    if (event.button === 1) {
      action = SystrayIconAction.MiddleClick;
    } else if (event.button === 2) {
      action = SystrayIconAction.RightClick;
    }

    invoke(SeelenCommand.SendSystemTrayIconAction, {
      id,
      action,
    });
  }

  function onDoubleClick(e: MouseEvent, id: string) {
    e.preventDefault();
    e.stopPropagation();
    invoke(SeelenCommand.SendSystemTrayIconAction, {
      id,
      action: SystrayIconAction.LeftDoubleClick,
    });
  }

  function setPinned(id: string, promoted: boolean) {
    invoke(SeelenCommand.SetSystemTrayIconPromoted, {
      id,
      promoted,
    });
  }
</script>

<li {@attach sortable.attach} class="system-tray-entry" data-dragging={sortable.isDragging}>
  <button
    class="system-tray-item"
    data-skin="transparent"
    data-blinking={item.isBlinking || undefined}
    onclick={(e) => onClick(e, item.sessionId)}
    ondblclick={(e) => onDoubleClick(e, item.sessionId)}
    onauxclick={(e) => {
      // `auxclick` is also fired for the right button, already handled by `oncontextmenu`
      if (e.button === 1) {
        onClick(e, item.sessionId);
      }
    }}
    oncontextmenu={(e) => onClick(e, item.sessionId)}
    onmouseenter={() => {
      // invoke(SeelenCommand.SendSystemTrayIconAction, {
      //   id: item.sessionId,
      //   action: SystrayIconAction.HoverEnter,
      // });
    }}
    onmousemove={() => {
      // invoke(SeelenCommand.SendSystemTrayIconAction, {
      //   id: item.sessionId,
      //   action: SystrayIconAction.HoverMove,
      // });
    }}
    onmouseleave={() => {
      // invoke(SeelenCommand.SendSystemTrayIconAction, {
      //   id: item.sessionId,
      //   action: SystrayIconAction.HoverLeave,
      // });
    }}
  >
    <div class="system-tray-item-icon-box">
      {#if !!item.iconPath}
        {#if item.isGlyph}
          <!-- single color glyph drawn for the taskbar theme, tinted by the theme instead -->
          <span
            class="system-tray-item-icon system-tray-item-icon-glyph"
            style:--icon-url={`url("${convertFileSrc(item.iconPath)}?hash=${item.iconImageHash || "null"}")`}
          ></span>
        {:else}
          <img
            class="system-tray-item-icon"
            src={convertFileSrc(item.iconPath) + `?hash=${item.iconImageHash || "null"}`}
            alt=""
          />
        {/if}
      {:else}
        <MissingIcon class="system-tray-item-icon" />
      {/if}
    </div>

    <span class="system-tray-item-label">
      {item.tooltip || item.guid || `${item.windowHandle}::${item.uid}`}
    </span>
  </button>

  <button
    data-skin="transparent"
    class="system-tray-item-pin"
    disabled={!item.key}
    onclick={() => setPinned(item.sessionId, !item.isPromoted)}
  >
    <Icon name={item.isPromoted ? "TbPinnedOff" : "TbPin"} />
  </button>
</li>
