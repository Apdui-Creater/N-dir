// 다운로드 페이지에서 보낸 의견을 이 계정이 자기 자신에게 메일로 보낸다.
const TO = 'ndir.supply@gmail.com';
const MAX_PER_DAY = 80; // 장난으로 메일이 쏟아지는 것을 막는 하루 한도

function doPost(e) {
  try {
    const d = JSON.parse(e.postData.contents);
    if (d.honey) return reply(true); // 자동 프로그램이 채운 칸이면 버린다
    const target = ['N-dir', 'N-Vkit'].includes(d.target) ? d.target : '';
    const text = String(d.text || '').trim().slice(0, 5000);
    const mail = String(d.mail || '').trim();
    if (!target || !text) return reply(false);

    const lock = LockService.getScriptLock();
    lock.waitLock(10000);
    const box = PropertiesService.getScriptProperties();
    const key = Utilities.formatDate(new Date(), 'Asia/Seoul', 'yyyy-MM-dd');
    const count = box.getProperty('day') === key ? Number(box.getProperty('count')) : 0;
    if (count >= MAX_PER_DAY) return reply(false);

    const ok = /^[^\s@,;<>]+@[^\s@,;<>]+\.[^\s@,;<>]+$/.test(mail) && mail.length <= 200;
    const m = {
      to: TO,
      name: target + ' 의견',
      subject: '[' + target + '] 오류 신고 및 개선 제안',
      body: '대상: ' + target + '\n답장 받을 이메일: ' + (ok ? mail : '없음') + '\n\n' + text,
    };
    if (ok) m.replyTo = mail;
    MailApp.sendEmail(m);
    box.setProperties({ day: key, count: String(count + 1) });
    return reply(true);
  } catch (err) {
    return reply(false);
  }
}

function reply(ok) {
  return ContentService.createTextOutput(JSON.stringify({ ok: ok })).setMimeType(ContentService.MimeType.JSON);
}
