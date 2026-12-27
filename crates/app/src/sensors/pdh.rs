//! Windows performance counters.

use windows::core::PCWSTR;
use windows::Win32::System::Performance::*;

const SUCCESS: u32 = 0;

pub struct Query(PDH_HQUERY);

/// Belongs to the query that created it, and must not outlive it.
#[derive(Clone, Copy)]
pub struct Counter(PDH_HCOUNTER);

pub struct Item {
    pub name: String,
    /// `None` when Windows marked this value as unusable.
    pub value: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// There is currently nothing to report, which is normal for an idle GPU.
    Empty,
    /// The list kept growing while it was read. Only this sample is lost.
    Busy,
    Broken(u32),
}

impl Query {
    pub fn open() -> Option<Self> {
        let mut handle = PDH_HQUERY::default();
        let status = unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut handle) };
        (status == SUCCESS).then_some(Self(handle))
    }

    /// Counter names are always English, whatever language Windows uses.
    pub fn add(&self, path: PCWSTR) -> Option<Counter> {
        let mut handle = PDH_HCOUNTER::default();
        let status = unsafe { PdhAddEnglishCounterW(self.0, path, 0, &mut handle) };
        (status == SUCCESS).then_some(Counter(handle))
    }

    pub fn collect(&self) -> Result<(), u32> {
        match unsafe { PdhCollectQueryData(self.0) } {
            SUCCESS => Ok(()),
            status => Err(status),
        }
    }
}

impl Drop for Query {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.0) };
    }
}

fn usable(value: &PDH_FMT_COUNTERVALUE) -> Option<f64> {
    if value.CStatus != PDH_CSTATUS_VALID_DATA && value.CStatus != PDH_CSTATUS_NEW_DATA {
        return None;
    }
    // Every counter here is requested as a double.
    let number = unsafe { value.Anonymous.doubleValue };
    (number.is_finite() && number >= 0.0).then_some(number)
}

impl Counter {
    pub fn value(self) -> Option<f64> {
        let mut value = PDH_FMT_COUNTERVALUE::default();
        let status =
            unsafe { PdhGetFormattedCounterValue(self.0, PDH_FMT_DOUBLE, None, &mut value) };
        (status == SUCCESS).then(|| usable(&value)).flatten()
    }

    /// Every instance of a counter with a `*` in its path.
    pub fn items(self) -> Result<Vec<Item>, Failure> {
        // Instances come and go between asking for the size and the data, so
        // a "too small" answer is retried a few times.
        let mut buffer: Vec<u64> = Vec::new();
        let mut size = 0;
        for _ in 0..4 {
            let mut count = 0;
            let pointer = (size > 0).then(|| buffer.as_mut_ptr().cast());
            let status = unsafe {
                PdhGetFormattedCounterArrayW(self.0, PDH_FMT_DOUBLE, &mut size, &mut count, pointer)
            };
            match status {
                SUCCESS if pointer.is_none() => return Ok(Vec::new()),
                SUCCESS => {
                    let items = unsafe {
                        std::slice::from_raw_parts(
                            buffer.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(),
                            count as usize,
                        )
                    };
                    return Ok(items
                        .iter()
                        .map(|item| Item {
                            name: if item.szName.is_null() {
                                String::new()
                            } else {
                                unsafe { item.szName.to_string() }.unwrap_or_default()
                            },
                            value: usable(&item.FmtValue),
                        })
                        .collect());
                }
                PDH_MORE_DATA if size > 0 => {
                    // 64-bit elements keep the items inside aligned.
                    buffer.resize((size as usize).div_ceil(8), 0);
                }
                PDH_MORE_DATA => return Err(Failure::Busy),
                PDH_NO_DATA | PDH_CSTATUS_NO_INSTANCE => return Err(Failure::Empty),
                other => return Err(Failure::Broken(other)),
            }
        }
        Err(Failure::Busy)
    }
}
