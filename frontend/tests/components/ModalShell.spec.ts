import { describe, it, expect } from 'vitest'
import { mount } from '@vue/test-utils'
import { defineComponent, h } from 'vue'
import ModalShell from '@/components/ModalShell.vue'

const shell = (props: Record<string, unknown> = {}) =>
  mount(ModalShell, {
    props: { title: 'Edit Training Step', ...props },
    slots: { default: '<p class="inside">body</p>' },
  })

describe('ModalShell', () => {
  it('names the dialog by its title, so a screen reader announces what opened', () => {
    const w = shell()
    const dialog = w.find('[role="dialog"]')
    const id = dialog.attributes('aria-labelledby')
    expect(id).toBeTruthy()
    expect(w.find(`[id="${id}"]`).text()).toBe('Edit Training Step')
    expect(dialog.attributes('aria-modal')).toBe('true')
  })

  it('gives two shells open in one page different title ids', () => {
    // One app, as on a real page where one modal opens another; useId counts
    // per app, so two separate mounts would both read v-0 and prove nothing.
    // Built with h() rather than a template, as DoorManagement.spec does: the
    // .vue import is typed only through a call, and no template compiler runs.
    const w = mount(
      defineComponent({
        setup: () => () =>
          h(ModalShell, { title: 'Outer' }, () => h(ModalShell, { title: 'Inner' })),
      })
    )
    const ids = w.findAll('[role="dialog"]').map((d) => d.attributes('aria-labelledby'))
    expect(ids).toHaveLength(2)
    expect(ids[0]).not.toBe(ids[1])
    expect(w.find(`[id="${ids[1]}"]`).text()).toBe('Inner')
  })

  it('shows a subtitle only when given one', () => {
    expect(shell().find('.subtitle').exists()).toBe(false)
    expect(shell({ subtitle: 'Lathe safety' }).find('.subtitle').text()).toBe('Lathe safety')
  })

  it('renders what it is given in its body', () => {
    expect(shell().find('.modal-body .inside').text()).toBe('body')
  })

  it('has a footer only when given one, below the body', () => {
    expect(shell().find('.modal-footer').exists()).toBe(false)
    const w = mount(ModalShell, {
      props: { title: 'T' },
      slots: {
        default: '<p class="inside">body</p>',
        footer: '<button class="done">Close</button>',
      },
    })
    expect(w.find('.modal-footer .done').exists()).toBe(true)
    expect(w.find('.modal-body .done').exists()).toBe(false)
    const content = w.find('.modal-content').element
    expect(content.lastElementChild?.classList.contains('modal-footer')).toBe(true)
  })

  it('closes from the scrim and the close button, and not from a click inside', async () => {
    const w = shell()
    await w.find('.modal-content').trigger('click')
    await w.find('.inside').trigger('click')
    expect(w.emitted('close')).toBeUndefined()

    await w.find('.modal-overlay').trigger('click')
    await w.find('.close-btn').trigger('click')
    expect(w.emitted('close')).toHaveLength(2)
  })

  it('labels the close button, which shows only a ×', () => {
    expect(shell().find('.close-btn').attributes('aria-label')).toBe('Close')
  })

  it('does not submit a form it sits in when closed', () => {
    expect(shell().find('.close-btn').attributes('type')).toBe('button')
  })

  it.each([
    ['sm', 'max-w-[500px]'],
    ['md', 'max-w-[600px]'],
    ['lg', 'max-w-[800px]'],
  ])('sizes a %s panel at %s', (size, cls) => {
    const classes = shell({ size }).find('.modal-content').classes()
    expect(classes).toContain(cls)
    expect(classes.filter((c) => c.startsWith('max-w-'))).toEqual([cls])
  })

  it('is medium unless told otherwise', () => {
    expect(shell().find('.modal-content').classes()).toContain('max-w-[600px]')
  })
})
